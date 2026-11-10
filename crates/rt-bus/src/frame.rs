/// One published payload: a byte range inside the bus arena.
///
/// JS never receives these bytes through an op. It receives the `(offset, len)`
/// pair and materializes a `Uint8Array` view over the arena it already has,
/// which is the zero-copy rule of `contracts.md` §7 applied to messaging.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    pub offset: u32,
    pub len: u32,
}
