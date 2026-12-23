use pretty_assertions::assert_eq;

use std::path::Path;

use rust_log_analyzer as rla;

const TEST_LOCATION: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests");

/// Reads `tests/{name}.txt`, an excerpt of a log as GitHub serves it, and sanitizes its lines the
/// way the server does.
///
/// Each excerpt is copied byte for byte from one job's log in rust-lang/rust CI, named in its test.
fn read_log(name: &str) -> Vec<String> {
    let log = std::fs::read(Path::new(TEST_LOCATION).join(format!("{name}.txt"))).unwrap();
    let ci = rla::ci::GitHubActions::new("DUMMY_TOKEN");
    rla::sanitize::split_lines(&log)
        .iter()
        .map(|line| String::from_utf8_lossy(&rla::sanitize::clean(&ci, line)).into_owned())
        .collect()
}

/// Returns the blocks of lines that `extract` prints for `lines`, using an empty index. An empty
/// index has never seen any of the text, so every line that isn't ignored and has more than a few
/// characters is printed.
fn extract_blocks(lines: &[String]) -> Vec<Vec<&str>> {
    let lines = lines.iter().map(rla::index::Sanitized).collect::<Vec<_>>();
    rla::extract::extract(&Default::default(), &Default::default(), &lines)
        .iter()
        .map(|block| block.iter().map(|line| line.0.as_str()).collect())
        .collect()
}

/// Returns every line that `extract` prints for `lines`, as in [`extract_blocks`].
fn printed_lines(lines: &[String]) -> Vec<&str> {
    extract_blocks(lines).concat()
}

#[test]
fn test_missing_line() {
    let lines = read_log("test_missing_line");
    let blocks = extract_blocks(&lines);

    let expected = r###"Current runner version: '2.320.0'
Runner name: 'ubuntu-20.04-4core-16gb_f6653e6045ce'
Runner group name: 'Default Larger Runners'
Machine name: 'runner'
##[group]Operating System
Ubuntu
20.04.6
LTS
##[endgroup]
##[group]Runner Image
Image: ubuntu-20.04
Version: 20240922.1.0
Included Software: https://github.com/actions/runner-images/blob/ubuntu20/20240922.1/images/ubuntu/Ubuntu2004-Readme.md
Image Release: https://github.com/actions/runner-images/releases/tag/ubuntu20%2F20240922.1
##[endgroup]
##[group]GITHUB_TOKEN Permissions
Contents: read
Metadata: read
Packages: read
##[endgroup]
Secret source: None
Prepare workflow directory
Prepare all required actions
Getting action download info
Download action repository 'msys2/setup-msys2@v2.22.0' (SHA:cc11e9188b693c2b100158c3322424c4cc1dadea)
Download action repository 'actions/checkout@v4' (SHA:eef61447b9ff4aafe5dcd4e0bbf5d482be7e7871)
Download action repository 'actions/upload-artifact@v4' (SHA:604373da6381bf24206979c74d06a550515601b9)
Complete job name: PR - mingw-check
##[group]Run git config --global core.autocrlf false
git config --global core.autocrlf false
shell: /usr/bin/bash --noprofile --norc -e -o pipefail {0}"###;

    assert_eq!(blocks[0].join("\n"), expected);
}

#[test]
fn test_clock_drift_block_is_ignored() {
    // Job 147897818593.
    // The block's lines aren't picked, but the last of them are printed as context for the first
    // line after it.
    assert_eq!(
        printed_lines(&read_log("test_clock_drift_block_is_ignored")),
        [
            "  local time: Tue Dec  8 23:21:18 UTC 2026",
            "  network time: Tue, 08 Dec 2026 23:21:19 GMT",
            "##[endgroup]",
            "sccache: Starting the server...",
        ]
    );
}

#[test]
fn test_dump_environment_output_is_ignored() {
    // Job 147897818593: the whole `src/ci/scripts/dump-environment.sh` step. Its header, its `env:`
    // block and the environment variables it prints are ignored. The last lines of the ignored
    // block, from the disk usage table, are printed as context for the sizes of the biggest files.
    let lines = read_log("test_dump_environment_output_is_ignored");
    let disk_usage = lines.iter().position(|line| line == "disk usage:").unwrap();
    let printed = printed_lines(&lines);
    assert!(printed.contains(&"biggest files in the working dir:"));
    // Empty lines are skipped, because the dump's empty lines are the same as one printed as context.
    for line in lines[..=disk_usage].iter().filter(|line| !line.is_empty()) {
        assert!(!printed.contains(&line.as_str()), "{line:?}");
    }
}

#[test]
fn test_env_block_is_ignored() {
    // Job 147897818593.
    // The block's lines aren't picked, but the last of them are printed as context for the first
    // line after it.
    assert_eq!(
        printed_lines(&read_log("test_env_block_is_ignored")),
        [
            "  SCCACHE_BUCKET: rust-lang-ci-sccache2",
            "  SCCACHE_REGION: us-west-1",
            "  CACHE_DOMAIN: ci-caches.rust-lang.org",
            "##[endgroup]",
            "##[group]Run actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1",
        ]
    );
}

#[test]
fn test_env_in_the_middle_of_a_line_does_not_start_a_block() {
    // Job 147973906542.
    let lines = read_log("test_env_in_the_middle_of_a_line_does_not_start_a_block");
    assert_eq!(printed_lines(&lines), lines);
}

#[test]
fn test_environment_variables_block_is_ignored() {
    // Job 147897818593.
    // The block's lines aren't picked, but the last of them are printed as context for the first
    // line after it.
    assert_eq!(
        printed_lines(&read_log("test_environment_variables_block_is_ignored")),
        [
            "tmpfs            1.6G   12K  1.6G   1% /run/user/1001",
            "",
            "biggest files in the working dir:",
            "512968 .",
            "216900 ./tests",
            "173992 ./tests/ui",
            "123260 ./src",
            "93132 ./src/tools",
            "65116 ./library",
            "60976 ./.git",
            "53040 ./.git/objects",
            "53032 ./.git/objects/pack",
        ]
    );
}

#[test]
fn test_errors_after_downloading_crates_are_found() {
    // Job 139913158393. Cargo doesn't print `Compiling` when downloading a crate fails.
    let lines = read_log("test_errors_after_downloading_crates_are_found");
    assert_eq!(printed_lines(&lines), lines);
}

#[test]
fn test_errors_in_checkout_submodules_are_found() {
    // Job 142130813689.
    let lines = read_log("test_errors_in_checkout_submodules_are_found");
    let printed = printed_lines(&lines);
    assert!(
        printed.iter().any(|line| line.contains("not our ref")),
        "{printed:?}"
    );
}

#[test]
fn test_errors_in_install_awscli_are_found() {
    // Job 137721368073.
    let lines = read_log("test_errors_in_install_awscli_are_found");
    let printed = printed_lines(&lines);
    assert!(
        printed
            .iter()
            .any(|line| line.contains("Could not resolve host: awscli.amazonaws.com")),
        "{printed:?}"
    );
}

#[test]
fn test_git_block_is_ignored() {
    // Job 147897818593.
    // The block's lines aren't picked, but the last of them are printed as context for the first
    // line after it.
    assert_eq!(
        printed_lines(&read_log("test_git_block_is_ignored")),
        [
            "git version 2.56.1",
            "##[endgroup]",
            "Copying '/home/runner/.gitconfig' to '/home/runner/work/_temp/69c6aeaa-a65d-4973-b8f8-428e4d3853b5/.gitconfig'",
        ]
    );
}
