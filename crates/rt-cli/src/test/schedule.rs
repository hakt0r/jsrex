//! The parent-side scheduler.
//!
//! Concurrency is weighted rather than counted: every file claims
//! `2^n` slots of a board whose capacity is `--jobs`, where `n` is its
//! [`Size`](rt_core::TestSize) rank. Default (`xxs`) files therefore fill the
//! machine exactly as before, while a resource-hungry file reserves the whole
//! board and runs alone.

use std::path::PathBuf;
use std::sync::{Condvar, Mutex};

use super::render::Progress;
use super::size;
use super::{modules, run_child, Args, FileOutcome};

pub(crate) fn run_files(
    files: &[PathBuf],
    args: &Args,
    progress: &Mutex<Progress>,
) -> Vec<Option<FileOutcome>> {
    let board = Mutex::new(Board::new(files, args));
    let signal = Condvar::new();
    let slots = Mutex::new(vec![None; files.len()]);
    let plans = modules::Plans::prepare(files, args.all_modules);
    let threads = args.jobs().min(files.len()).max(1);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| work(files, args, &board, &signal, &slots, &plans, progress));
        }
    });
    slots
        .into_inner()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn work(
    files: &[PathBuf],
    args: &Args,
    board: &Mutex<Board>,
    signal: &Condvar,
    slots: &Mutex<Vec<Option<FileOutcome>>>,
    plans: &modules::Plans,
    progress: &Mutex<Progress>,
) {
    while let Some(index) = claim(board, signal) {
        let outcome = run_child(&files[index], index, plans, args);
        let failed = !outcome.passed() && args.bail;
        if let Ok(mut progress) = progress.lock() {
            progress.file(&files[index], &outcome);
        }
        store(slots, index, outcome);
        release(board, signal, index);
        if failed {
            halt(board, signal);
        }
    }
}

/// Wait until a pending file fits the free capacity, then reserve its slots.
fn claim(board: &Mutex<Board>, signal: &Condvar) -> Option<usize> {
    let mut board = board.lock().ok()?;
    loop {
        if board.stop {
            return None;
        }
        if let Some(index) = board.claim() {
            return Some(index);
        }
        if board.pending.is_empty() {
            return None;
        }
        board = signal.wait(board).ok()?;
    }
}

fn release(board: &Mutex<Board>, signal: &Condvar, index: usize) {
    if let Ok(mut board) = board.lock() {
        board.release(index);
    }
    signal.notify_all();
}

fn halt(board: &Mutex<Board>, signal: &Condvar) {
    if let Ok(mut board) = board.lock() {
        board.stop = true;
    }
    signal.notify_all();
}

fn store(slots: &Mutex<Vec<Option<FileOutcome>>>, index: usize, outcome: FileOutcome) {
    if let Ok(mut slots) = slots.lock() {
        if let Some(slot) = slots.get_mut(index) {
            *slot = Some(outcome);
        }
    }
}

/// The shared book: `capacity` slots, one file's cost claimed while it runs.
///
/// A file heavier than the whole board still runs, alone — `used == 0` always
/// fits, and its cost then blocks every other claim until it finishes.
struct Board {
    pending: Vec<usize>,
    costs: Vec<usize>,
    capacity: usize,
    used: usize,
    stop: bool,
}

impl Board {
    fn new(files: &[PathBuf], args: &Args) -> Self {
        let costs = files
            .iter()
            .map(|file| size::scan(file).capped(args.below).slots())
            .collect();
        Self {
            pending: (0..files.len()).collect(),
            costs,
            capacity: args.jobs(),
            used: 0,
            stop: false,
        }
    }

    fn claim(&mut self) -> Option<usize> {
        let position = self.pending.iter().position(|&index| self.fits(index))?;
        let index = self.pending.remove(position);
        self.used += self.costs[index];
        Some(index)
    }

    fn fits(&self, index: usize) -> bool {
        self.used == 0 || self.used + self.costs[index] <= self.capacity
    }

    fn release(&mut self, index: usize) {
        self.used = self.used.saturating_sub(self.costs[index]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rt_core::TestSize;

    fn args(below: Option<TestSize>) -> Args {
        Args {
            paths: Vec::new(),
            serial: false,
            jobs: None,
            bail: false,
            update: false,
            json: false,
            timings: false,
            all_modules: false,
            filter: None,
            below,
            reporter: super::super::render::Reporter::Default,
            timeout: None,
        }
    }

    fn board_with(costs: Vec<usize>, capacity: usize) -> Board {
        Board {
            pending: (0..costs.len()).collect(),
            costs,
            capacity,
            used: 0,
            stop: false,
        }
    }

    #[test]
    fn board_costs_follow_the_scan_and_the_ceiling() {
        let dir = std::env::temp_dir().join(format!("jsrex-size-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("heavy.test.js");
        std::fs::write(&file, "test('heavy', () => {}).size('xl')\n").unwrap();

        assert_eq!(Board::new(&[file.clone()], &args(None)).costs, vec![32]);
        assert_eq!(Board::new(&[file], &args(Some(TestSize::M))).costs, vec![8]);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn heavy_files_claim_the_whole_board() {
        let mut board = board_with(vec![8, 1, 1], 8);
        assert_eq!(board.claim(), Some(0));
        assert_eq!(board.claim(), None);
        board.release(0);
        assert_eq!(board.claim(), Some(1));
        assert_eq!(board.claim(), Some(2));
        assert_eq!(board.claim(), None);
    }

    #[test]
    fn an_oversized_file_still_runs_alone() {
        let mut board = board_with(vec![32, 32], 4);
        assert_eq!(board.claim(), Some(0));
        assert_eq!(board.claim(), None);
        board.release(0);
        assert_eq!(board.claim(), Some(1));
    }
}
