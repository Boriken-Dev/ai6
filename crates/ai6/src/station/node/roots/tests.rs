use super::*;

/// A host laid out as a Station's usually is, with paths that hold on every platform.
fn layout() -> Layout {
    let base = std::env::temp_dir().join("ai6-roots");
    Layout::new(base.join("state"))
        .identity_dir(Some(base.join("identity")))
        .config_path(Some(base.join("etc").join("ai6.cfg")))
        .install_dir(Some(base.join("opt")))
}

fn text(path: PathBuf) -> String {
    path.display().to_string()
}

#[test]
fn the_default_roots_exclude_the_state_identity_and_configuration_directories_and_releases() {
    let layout = layout();
    let roots = default_roots(&layout, &[]);
    assert!(roots.refused.is_empty());
    assert_eq!(roots.roots.len(), 2, "{:?}", roots.roots);
    for root in &roots.roots {
        let root = Path::new(root);
        for held in layout.protected() {
            // The log directory lies in the state directory, and is the one root that may.
            if !within(root, &layout.logs()) {
                assert!(
                    !within(root, &held) && !within(&held, root),
                    "{} overlaps {}",
                    root.display(),
                    held.display()
                );
            }
        }
    }
    assert_eq!(roots.roots[0], text(layout.logs()));
    let install = layout.install_dir.clone().unwrap();
    assert_eq!(roots.roots[1], text(install.join("incoming")));
}

#[test]
fn a_file_root_that_overlaps_what_the_node_keeps_is_left_out_and_named() {
    let layout = layout();
    let install = layout.install_dir.clone().unwrap();
    let state = layout.state_dir.clone();
    let base = state.parent().unwrap().to_path_buf();
    let overlapping = [
        text(state.clone()),
        text(state.join("node")),
        text(layout.identity_dir.clone().unwrap().join("keys")),
        text(base.join("etc")),
        text(install.join("releases").join("1")),
        text(install.clone()),
        text(base.clone()),
    ];
    let roots = default_roots(&layout, &overlapping);
    assert_eq!(roots.roots.len(), 2, "kept {:?}", roots.roots);
    assert_eq!(
        roots.refused.len(),
        overlapping.len(),
        "{:?}",
        roots.refused
    );
}

#[test]
fn a_file_root_elsewhere_or_in_the_logs_is_kept() {
    let layout = layout();
    let base = layout.state_dir.parent().unwrap().to_path_buf();
    let data = text(base.join("data"));
    let logs = text(layout.logs().join("old"));
    let roots = default_roots(&layout, &[data.clone(), logs.clone()]);
    assert!(roots.refused.is_empty(), "{:?}", roots.refused);
    assert!(roots.roots.contains(&data) && roots.roots.contains(&logs));
}

#[test]
fn a_relative_file_root_or_one_with_a_parent_step_is_left_out() {
    let layout = layout();
    let escaping = text(layout.state_dir.join("logs").join("..").join("node"));
    let roots = default_roots(&layout, &["data".to_owned(), escaping]);
    assert_eq!(roots.roots.len(), 2);
    assert_eq!(roots.refused.len(), 2, "{:?}", roots.refused);
}
