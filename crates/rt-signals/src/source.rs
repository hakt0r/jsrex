use crate::cells::Signals;

/// A native event producer.
///
/// A source never calls into JS and never invents versions: it is handed the
/// [`Signals`] registry and writes through [`Signals::set`], which assigns the
/// cell's next version and queues the [`Update`](crate::Update). `set` is the
/// only way into the update buffer, so a source cannot desync a cell's value
/// from its version.
///
/// The registry applies the drained batch later, inside one `batch()`.
pub trait Source: Send {
    fn poll(&mut self, signals: &mut Signals);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer::Update;
    use crate::cells::CellId;

    /// A hand-rolled source proves `Source` is object-safe and that a source
    /// reaches the buffer only through `Signals::set` (it holds no version).
    struct Bump {
        cell: CellId,
    }

    impl Source for Bump {
        fn poll(&mut self, signals: &mut Signals) {
            let next = signals.get::<u32>(self.cell).copied().unwrap_or(0) + 1;
            signals.set(self.cell, next);
        }
    }

    #[test]
    fn source_dyn_dispatches_through_registry() {
        let mut signals = Signals::new();
        let cell = signals.alloc(0u32);
        let mut bump = Bump { cell };
        let source: &mut dyn Source = &mut bump;

        source.poll(&mut signals);
        assert_eq!(signals.get::<u32>(cell), Some(&1));

        source.poll(&mut signals);
        assert_eq!(signals.get::<u32>(cell), Some(&2));

        assert_eq!(
            signals.drain(),
            vec![Update { cell, version: 1 }, Update { cell, version: 2 },]
        );
        assert!(signals.drain().is_empty());
    }
}
