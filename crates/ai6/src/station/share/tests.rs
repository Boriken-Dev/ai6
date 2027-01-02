use std::net::{Ipv4Addr, TcpStream};
use std::sync::Arc;

use bohio::policy::Permission;

use super::harness::{Fleet, Host, git, git_output, program, repository};
use super::*;

/// Station `b`, which asks, and Station `a`'s node, which grants `b` by `shares`. `a` lends
/// `checkouts` and keeps its repositories in `kept`.
struct Pair {
    host: Host,
    b: Arc<Fleet>,
    sharing: Sharing,
    a_home: tempfile::TempDir,
}

fn pair(checkouts: &[(&str, &Path)]) -> Pair {
    let a_home = tempfile::tempdir().unwrap();
    let shares = Shares::new(a_home.path().join("shared"));
    shares.make_kept();
    shares.set(
        checkouts
            .iter()
            .map(|(operation, path)| Share {
                operation: (*operation).to_owned(),
                path: path.to_path_buf(),
                stations: Vec::new(),
            })
            .collect(),
    );
    let host = Host::new();
    let b = Fleet::new("b");
    host.grant(b.id(), shares.grant("b").expect("a grant"));
    b.knows("a", Ok(host.address()));
    let sharing = Sharing::new(b.clone(), program(), Shares::default());
    Pair {
        host,
        b,
        sharing,
        a_home,
    }
}

fn ext() -> Vec<(&'static str, &'static str)> {
    vec![("GIT_ALLOW_PROTOCOL", "ext")]
}

#[test]
fn a_station_is_lent_git_on_the_checkouts_its_record_allows_and_on_the_kept_repositories() {
    let shares = Shares::new("/state/shared");
    shares.set(vec![
        Share {
            operation: "open".to_owned(),
            path: "/work/open".into(),
            stations: Vec::new(),
        },
        Share {
            operation: "closed".to_owned(),
            path: "/work/closed".into(),
            stations: vec!["c".to_owned()],
        },
    ]);
    let for_b = shares.folders("b");
    assert_eq!(for_b.read, vec![PathBuf::from("/work/open")]);
    assert_eq!(for_b.write, vec![PathBuf::from("/state/shared")]);
    assert_eq!(shares.folders("c").read.len(), 2);

    let grant = shares.grant("b").unwrap();
    assert!(grant.allows(Permission::Git));
    for other in Permission::ALL.iter().filter(|p| **p != Permission::Git) {
        assert!(!grant.allows(*other), "{other:?}");
    }
    assert_eq!(grant.git_read(), [PathBuf::from("/work/open")]);
    assert_eq!(grant.git_write(), [PathBuf::from("/state/shared")]);
    assert!(Shares::default().grant("b").is_none());
}

#[test]
fn a_pipe_answers_one_call_and_no_second() {
    let checkout = tempfile::tempdir().unwrap();
    repository(checkout.path(), "README.md", "only-here.txt");
    let pair = pair(&[("G", checkout.path())]);
    let asked = Asked::Checkout {
        path: repository_of(checkout.path()).unwrap(),
    };
    let lend = pair.sharing.lend("a", &asked).unwrap();
    assert!(crate::station::made_address::is_made(lend.address()));
    assert_eq!(lend.protocols(), "ext");

    // Someone who does not hold the token is not answered, and the pipe is still there.
    let endpoint = lend.address().rsplit(' ').nth(1).unwrap();
    let port: u16 = endpoint.split('.').next().unwrap().parse().unwrap();
    let mut stranger = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    writeln!(stranger, "{} git-upload-pack", "0".repeat(32)).unwrap();
    let mut said = String::new();
    let _ = BufReader::new(stranger).read_line(&mut said);
    assert_eq!(said, "", "a connection with no token was answered");

    let env = ext();
    let first = git_output(checkout.path(), &["ls-remote", lend.address()], &env);
    let listed = String::from_utf8_lossy(&first.stdout).into_owned();
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    assert!(listed.contains("refs/heads/main"), "{listed}");

    let second = git_output(checkout.path(), &["ls-remote", lend.address()], &env);
    assert!(!second.status.success(), "a second call was answered");
}

#[test]
fn a_clone_over_a_pipe_brings_the_commits_no_remote_has() {
    let checkout = tempfile::tempdir().unwrap();
    repository(checkout.path(), "README.md", "only-here.txt");
    let pair = pair(&[("G", checkout.path())]);
    let lend = pair
        .sharing
        .lend(
            "a",
            &Asked::Checkout {
                path: repository_of(checkout.path()).unwrap(),
            },
        )
        .unwrap();
    let mine = tempfile::tempdir().unwrap();
    let target = mine.path().join("copy");
    let cloned = git_output(
        mine.path(),
        &[
            "clone",
            "--quiet",
            "--",
            lend.address(),
            target.to_str().unwrap(),
        ],
        &ext(),
    );
    assert!(
        cloned.status.success(),
        "{}",
        String::from_utf8_lossy(&cloned.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(target.join("only-here.txt")).unwrap(),
        "not pushed anywhere\n"
    );
}

#[test]
fn a_path_outside_the_granted_folders_is_refused_by_the_node() {
    let lent = tempfile::tempdir().unwrap();
    let private = tempfile::tempdir().unwrap();
    repository(lent.path(), "README.md", "lent.txt");
    repository(private.path(), "SECRET.md", "secret.txt");
    let pair = pair(&[("G", lent.path())]);
    let mine = tempfile::tempdir().unwrap();
    for path in [
        private.path().join(".git"),
        lent.path()
            .join("..")
            .join(private.path().file_name().unwrap())
            .join(".git"),
    ] {
        let path = path.to_string_lossy().into_owned();
        let lend = pair.sharing.lend("a", &Asked::Checkout { path }).unwrap();
        let target = mine.path().join("stolen");
        let cloned = git_output(
            mine.path(),
            &[
                "clone",
                "--quiet",
                "--",
                lend.address(),
                target.to_str().unwrap(),
            ],
            &ext(),
        );
        let said = String::from_utf8_lossy(&cloned.stderr).into_owned();
        assert!(!cloned.status.success(), "a folder nobody lent was cloned");
        assert!(
            said.contains("Station a"),
            "the reason names the Station: {said}"
        );
        assert!(!target.join("SECRET.md").exists());
    }
    // The checkout is lent to read: a push that reaches the node is refused by it, and nothing
    // is written.
    let link = pair.sharing.link("a").unwrap();
    let pipe = Pipe::open(
        link,
        "a",
        Service::ReceivePack,
        repository_of(lent.path()).unwrap(),
        Duration::from_secs(10),
    )
    .unwrap();
    let address = ext_address(&program(), pipe.endpoint());
    let pushed = git_output(
        lent.path(),
        &["push", &address, "main:refs/heads/pushed"],
        &ext(),
    );
    let said = String::from_utf8_lossy(&pushed.stderr).into_owned();
    assert!(!pushed.status.success(), "a checkout was written to");
    assert!(said.contains("Station a"), "{said}");
    assert!(!git(lent.path(), &["branch", "--list", "pushed"]).contains("pushed"));
}

#[test]
fn a_kept_repository_is_made_by_the_first_push_and_read_back_by_a_fetch() {
    let work = tempfile::tempdir().unwrap();
    repository(work.path(), "README.md", "saved.txt");
    let pair = pair(&[]);
    let kept = Asked::Kept {
        operation: "G".to_owned(),
        push: true,
    };
    let lend = pair.sharing.lend("a", &kept).unwrap();
    let pushed = git_output(
        work.path(),
        &["push", "--quiet", lend.address(), "main:refs/heads/mission"],
        &ext(),
    );
    assert!(
        pushed.status.success(),
        "{}",
        String::from_utf8_lossy(&pushed.stderr)
    );
    assert!(pair.a_home.path().join("shared").join("G.git").is_dir());

    let fetch = Asked::Kept {
        operation: "G".to_owned(),
        push: false,
    };
    let lend = pair.sharing.lend("a", &fetch).unwrap();
    let other = tempfile::tempdir().unwrap();
    git(other.path(), &["init", "--quiet"]);
    let fetched = git_output(
        other.path(),
        &["fetch", "--quiet", lend.address(), "refs/heads/mission"],
        &ext(),
    );
    assert!(
        fetched.status.success(),
        "{}",
        String::from_utf8_lossy(&fetched.stderr)
    );
    let shown = git(other.path(), &["show", "FETCH_HEAD:saved.txt"]);
    assert_eq!(shown, "not pushed anywhere\n");
}

#[test]
fn a_dark_or_off_station_is_named_in_the_reason() {
    let checkout = tempfile::tempdir().unwrap();
    repository(checkout.path(), "README.md", "x.txt");
    let mut pair = pair(&[("G", checkout.path())]);
    let asked = Asked::Checkout {
        path: repository_of(checkout.path()).unwrap(),
    };
    // It published no node.
    let why = pair.sharing.lend("nowhere", &asked).err().expect("no node");
    assert!(why.contains("nowhere"), "{why}");
    // Its node is off.
    pair.host.go();
    let why = pair
        .sharing
        .lend("a", &asked)
        .err()
        .expect("a node that is off");
    assert!(why.contains("Station a") || why.contains("\"a\""), "{why}");
    // It does not know this Station.
    pair.b.knows("a", Err("Station \"a\" is dark".to_owned()));
    let why = pair
        .sharing
        .lend("a", &asked)
        .err()
        .expect("a dark Station");
    assert!(why.contains("a"), "{why}");
}

#[test]
fn a_checkout_that_belongs_to_another_account_is_explained() {
    let lend = Lend {
        address: "ext::/p/ai6 theater git-stream 1.x %S".to_owned(),
        word: "station:a".to_owned(),
        protocols: "ext",
        _pipe: None,
    };
    let said = lend.said(
        "fatal: detected dubious ownership in repository at '/work/g' for ext::/p/ai6 theater git-stream 1.x %S",
    );
    assert!(
        said.contains("station:a") && !said.contains("ext::"),
        "{said}"
    );
    assert!(said.contains("safe.directory"), "{said}");
}
