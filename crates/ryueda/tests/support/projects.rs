//! Projects built through the CLI by script, for the test targets that
//! read them (ryueda 20.E): the buck and the RP2040. Each target runs
//! the commands its own way (its ID seed, its threads), so they take the
//! runner; the scripts' modules are the including target's
//! (`buck`, `buck_parts`, `buck_board`, `rp2040`, `rp2040_parts`,
//! `rp2040_board`), as the support files' `super::draw` is.

#![allow(dead_code)]

use super::{buck, buck_board, buck_parts, rp2040, rp2040_board, rp2040_parts};
use std::path::{Path, PathBuf};

/// One command, in a folder: its answer is the runner's to judge.
pub type Run<'a> = &'a dyn Fn(&Path, &[&str]);

pub const BUCK_BOARD: &str = buck_board::BOARD;
pub const RP2040_BOARD: &str = rp2040_board::BOARD;

fn files(dir: &Path, files: Vec<(String, String)>) {
    for (path, text) in files {
        let at = dir.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
}

fn script(dir: &Path, run: Run, script: Vec<Vec<String>>) {
    for args in script {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        run(dir, &args);
    }
}

/// The buck, its parts and its routed board, in `board`.
pub fn make_buck(board: &Path, run: Run) {
    std::fs::create_dir_all(board).unwrap();
    run(board, &["init", "--no-agents-md"]);
    files(board, buck_parts::footprints());
    script(
        board,
        run,
        buck::script()
            .into_iter()
            .chain(buck_parts::script())
            .chain(buck_board::script())
            .collect(),
    );
}

/// The RP2040 routed, in `dir/rp2040`, with `more` files written and
/// `then` run after its board.
pub fn make_rp2040(
    dir: &Path,
    run: Run,
    more: Vec<(String, String)>,
    then: Vec<Vec<String>>,
) -> PathBuf {
    let rp = dir.join("rp2040");
    std::fs::create_dir_all(&rp).unwrap();
    run(&rp, &["init"]);
    files(
        &rp,
        rp2040_parts::footprints().into_iter().chain(more).collect(),
    );
    script(
        &rp,
        run,
        rp2040::script()
            .into_iter()
            .chain(rp2040_parts::script())
            .chain(rp2040_board::script())
            .chain(then)
            .collect(),
    );
    rp
}
