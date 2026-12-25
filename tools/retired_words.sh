#!/bin/sh
# The retired words, found in the tracked files: those that judge a setting. AI6 compares a setting against the
# policy the person chose and says what the value does; it has no opinion of its own to put into a word.
#
#   sh tools/retired_words.sh           every occurrence, as path:line:text; empty when none is left
#   sh tools/retired_words.sh S1        the occurrences in the paths branch S1 owns
#   sh tools/retired_words.sh --counts  one "path count" line per file that holds any
#
# Two searches: the verb, its forms and the comparatives
# without regard to case, and the bare word and its prefix form as a word. The owners of the paths
# are in tools/retired_words_owners.txt, what may remain per file in tools/retired_words_allow.txt
# (the test `retired_words_do_not_grow` holds the two to the counts). The changelog and the
# regenerated public API snapshots are not searched: one is a record of the past, the other is
# written by a generator.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
mode=${1:-all}

# A checkout is searched by git: tracked files and new ones it does not ignore. A tree made by `git archive` has no
# .git and is searched whole: it holds only what was tracked.
search() {
    if [ -e "$root/.git" ]; then
        git -C "$root" grep --untracked -n -I "$@" -- . \
            ':!CHANGELOG.md' ':!tools/public-api' ':!tools/retired_words*' || true
    else
        grep -r -n -I --exclude-dir=.git --exclude-dir=target --exclude-dir=public-api \
            --exclude=CHANGELOG.md "$@" "$root" \
            | sed "s|^$root/||" | grep -v '^tools/retired_words' || true
    fi
}

found() {
    {
        search -i -E 'weaken|loosen|looser|loosest|weaker'
        search -E '\bweak\b|\bweak_'
    } | sort -t: -k1,1 -k2,2n -u
}

owned_by() {
    awk -v branch="$1" -v owners="$root/tools/retired_words_owners.txt" '
        BEGIN {
            while ((getline line < owners) > 0) {
                if (line ~ /^#/ || line == "") continue
                split(line, f, " ")
                n++; prefix[n] = f[1]; who[n] = f[2]
            }
        }
        {
            path = $0; sub(/:.*/, "", path)
            owner = ""; best = -1
            base = path; sub(/.*\//, "", base)
            if (base == "AGENTS.md" || base == "README.md") { owner = "S16"; best = 0 }
            for (i = 1; i <= n; i++) {
                p = prefix[i]
                if ((substr(path, 1, length(p)) == p) && length(p) > best) { best = length(p); owner = who[i] }
            }
            if (owner == branch) print
        }'
}

case "$mode" in
all) found ;;
--counts) found | awk -F: '{ c[$1]++ } END { for (p in c) print p, c[p] }' | sort ;;
S[0-9]*) found | owned_by "$mode" ;;
*) echo "usage: retired_words.sh [Sn | --counts]" >&2; exit 2 ;;
esac
