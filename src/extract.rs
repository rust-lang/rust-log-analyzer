use crate::index::{Index, IndexData};
use std::mem;

/// We ignore certain blocks of text that are likely to generate false positives.
/// If `line` starts a block that should be ignored, returns the text that marks
/// the end of the block. Otherwise, returns `None`.
fn ignore_block_end(line: &[u8]) -> Option<&'static [u8]> {
    // Skip environment variables
    if line == b"##[group]Run src/ci/scripts/dump-environment.sh" {
        return Some(b"##[group]");
    }
    // Skip initialization as it involves submodules, which can change often
    if line == b"##[group]Run src/ci/scripts/checkout-submodules.sh" {
        return Some(b"##[group]");
    }
    // Skip AWS cli installation, it involves network (so changes)
    if line == b"##[group]Run src/ci/scripts/install-awscli.sh" {
        return Some(b"##[group]");
    }
    // Skip all groups invoking git commands
    if line.starts_with(b"[command]/usr/bin/git") {
        return Some(b"##[endgroup]");
    }
    // Skip clock drift checks
    if line == b"##[group]Clock drift check" {
        return Some(b"##[endgroup]");
    }
    // Skip environment variable dumps, as these can contain e.g. a SHA which is different in every
    // build.
    if line == b"env:" {
        return Some(b"##[endgroup]");
    }
    // See src/ci/scripts/dump-environment.sh in rust-lang/rust
    if line == b"environment variables:" {
        return Some(b"biggest files in the working dir:");
    }
    None
}

pub struct Config {
    pub unique_5gram_max_index: u32,
    pub block_merge_distance: usize,
    pub block_separator_max_score: u32,
    pub unique_line_min_score: u32,
    pub block_max_lines: usize,
    pub context_lines: usize,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            unique_5gram_max_index: 10,
            block_merge_distance: 8,
            block_separator_max_score: 0,
            unique_line_min_score: 50,
            block_max_lines: 500,
            context_lines: 4,
        }
    }
}

pub fn score<I: IndexData>(config: &Config, index: &Index, line: &I) -> u32 {
    index
        .scores(line)
        .filter(|&val| val <= config.unique_5gram_max_index)
        .map(|val| config.unique_5gram_max_index - val)
        .sum()
}

enum State {
    SearchingSectionStart,
    SearchingOutlier,
    Printing,
    Ignoring(&'static [u8]),
}

#[derive(Copy, Clone)]
struct Line<'i, I: IndexData + 'i> {
    score: u32,
    line: &'i I,
}

pub fn extract<'i, I: IndexData + 'i>(
    config: &Config,
    index: &Index,
    lines: &'i [I],
) -> Vec<Vec<&'i I>> {
    assert!(config.context_lines < config.block_merge_distance);

    let lines: Vec<Line<_>> = lines
        .iter()
        .map(|line| Line {
            line,
            score: score(config, index, line),
        })
        .collect();

    let mut i = 0;
    let mut state = State::SearchingSectionStart;
    let mut section_start = 0;
    let mut prev_section_end = 0;

    let mut active_block = vec![];
    let mut blocks = vec![];

    let mut trailing_context = 0;

    while i < lines.len() {
        if let Some(block_end_line) = ignore_block_end(lines[i].line.sanitized()) {
            trailing_context = 0;

            if let State::Printing = state {
                if !active_block.is_empty() {
                    blocks.push(mem::replace(&mut active_block, vec![]));
                }
            }

            state = State::Ignoring(block_end_line);
            i += 1;
            continue;
        }

        match state {
            State::Ignoring(block_end_line) => {
                if lines[i]
                    .line
                    .sanitized()
                    .windows(block_end_line.len())
                    .any(|w| w == block_end_line)
                {
                    state = State::SearchingSectionStart;
                }

                i += 1;
                continue;
            }

            State::SearchingSectionStart => {
                if lines[i].score > config.block_separator_max_score {
                    state = State::SearchingOutlier;
                    section_start = i;
                } else {
                    if trailing_context > 0 {
                        trailing_context -= 1;
                        blocks.last_mut().unwrap().push(lines[i].line);
                        prev_section_end = i;
                    }

                    i += 1;
                    continue;
                }
            }

            State::SearchingOutlier => {
                if lines[i].score <= config.block_separator_max_score {
                    if trailing_context > 0 {
                        trailing_context -= 1;
                        blocks.last_mut().unwrap().push(lines[i].line);
                        prev_section_end = i;
                    }

                    state = State::SearchingSectionStart;
                    i += 1;
                    continue;
                }

                if lines[i].score >= config.unique_line_min_score {
                    trailing_context = 0;

                    let start_printing;

                    if prev_section_end + config.block_merge_distance >= section_start {
                        if !blocks.is_empty() {
                            let last_idx = blocks.len() - 1;
                            active_block = blocks.remove(last_idx);
                        }
                        // prev_section_end' line already contained in some block, so start
                        // from next one. (Except from case from State::Printing and empty active_block,
                        // idk?).
                        start_printing = prev_section_end + 1;
                    } else {
                        start_printing = section_start.saturating_sub(config.context_lines);
                    }

                    for j in start_printing..i {
                        active_block.push(lines[j].line);
                    }

                    state = State::Printing;
                } else {
                    if trailing_context > 0 {
                        trailing_context -= 1;
                        blocks.last_mut().unwrap().push(lines[i].line);
                        prev_section_end = i;

                        // No need to update section_start since we'll trigger the `merge` case above
                        // anyway (prev_section_end >= section_start).
                    }

                    i += 1;
                    continue;
                }
            }

            State::Printing => {
                if lines[i].score <= config.block_separator_max_score {
                    if !active_block.is_empty() {
                        active_block.push(lines[i].line);
                        blocks.push(mem::replace(&mut active_block, vec![]));
                    }
                    prev_section_end = i;
                    state = State::SearchingSectionStart;

                    trailing_context = config.context_lines;
                } else {
                    active_block.push(lines[i].line);
                }

                i += 1;
                continue;
            }
        }
    }

    if !active_block.is_empty() {
        blocks.push(active_block);
    }

    blocks.retain(|block| !block.is_empty());
    blocks
        .iter_mut()
        .for_each(|block| block.truncate(config.block_max_lines));

    blocks
}
