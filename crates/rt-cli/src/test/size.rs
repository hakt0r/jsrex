//! Static size scan: the scheduler decides how many files share the machine
//! *before* it runs them, and sizes are only declared inside the worker.
//!
//! A size is chained off the registration result (`describe(…).size('m')`,
//! `test(…).size('xl')`), so the parent reads a literal `.size('…')` call whose
//! head ends in `)`. The same restriction `mock.module` has, for the same
//! reason — no evaluation. Anything computed falls back to `xxs`, so the scan can
//! over-weight a file but never under-schedule one.

use std::path::Path;

use rt_core::TestSize;

pub(crate) fn scan(path: &Path) -> TestSize {
    std::fs::read_to_string(path).map_or(TestSize::DEFAULT, |source| scan_source(&source))
}

fn scan_source(source: &str) -> TestSize {
    source
        .match_indices(".size")
        .filter(|(at, _)| is_chained(source, *at))
        .filter_map(|(at, _)| literal(&source[at + ".size".len()..]))
        .filter_map(TestSize::parse)
        .fold(TestSize::DEFAULT, TestSize::max)
}

fn is_chained(source: &str, at: usize) -> bool {
    source
        .get(..at)
        .map(str::trim_end)
        .is_some_and(|head| head.ends_with(')'))
}

fn literal(tail: &str) -> Option<&str> {
    let tail = tail.trim_start().strip_prefix('(')?.trim_start();
    let quote = tail.chars().next()?;
    if quote != '\'' && quote != '"' {
        return None;
    }
    let body = tail.get(1..)?;
    body.get(..body.find(quote)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_the_heaviest_chained_literal_in_the_file() {
        assert_eq!(
            scan_source("describe('codec', () => {}).size('s')\ntest('a', fn).size('xl')"),
            TestSize::Xl
        );
        assert_eq!(
            scan_source("describe(\"x\", () => {}).size(\"m\")"),
            TestSize::M
        );
        assert_eq!(scan_source("test('a', fn)\n  .size( 'l' )"), TestSize::L);
        assert_eq!(scan_source("test('plain', () => {})"), TestSize::Xxs);
    }

    #[test]
    fn ignores_properties_and_computed_sizes() {
        assert_eq!(scan_source("buffer.size('xl')"), TestSize::Xxs);
        assert_eq!(scan_source("test.size('xl')"), TestSize::Xxs);
        assert_eq!(scan_source("test('a', fn).size(level)"), TestSize::Xxs);
        assert_eq!(scan_source("test('a', fn).sizeOf('xl')"), TestSize::Xxs);
        assert_eq!(scan_source("test('a', fn).size('xxl')"), TestSize::Xxs);
    }
}
