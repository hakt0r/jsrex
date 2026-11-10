/// The identity provider. It stores values as written and has no master key.
///
/// It is never selected by detection; `Provider::Plaintext` must be requested
/// explicitly (`--provider plaintext`).
pub const SCOPE: &str = "plaintext";
