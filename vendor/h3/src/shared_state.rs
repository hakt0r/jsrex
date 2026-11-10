//! This module represents the shared state of the h3 connection

use std::{
    borrow::Cow,
    sync::{atomic::AtomicBool, Mutex, OnceLock},
    task::Poll,
};

use futures_util::task::AtomicWaker;
use bytes::Bytes;

use crate::{
    config::Settings,
    error::internal_error::ErrorOrigin,
    qpack::{Decoded, DecoderError, EncoderError, HeaderField, QpackState},
};

#[derive(Debug)]
/// This struct represents the shared state of the h3 connection and the stream structs
pub struct SharedState {
    /// The settings, sent by the peer
    settings: OnceLock<Settings>,
    /// The connection error
    connection_error: OnceLock<ErrorOrigin>,
    /// The connection is closing
    closing: AtomicBool,
    /// Waker for the connection
    waker: AtomicWaker,
    /// Dynamic QPACK encoder/decoder, shared by every request stream.
    qpack: Mutex<QpackState>,
    /// Woken when the decoder gains a new dynamic-table entry.
    qpack_progress: AtomicWaker,
}

impl Default for SharedState {
    fn default() -> Self {
        Self {
            settings: OnceLock::new(),
            connection_error: OnceLock::new(),
            closing: AtomicBool::new(false),
            waker: AtomicWaker::new(),
            qpack: Mutex::new(QpackState::new()),
            qpack_progress: AtomicWaker::new(),
        }
    }
}

impl SharedState {
    fn qpack(&self) -> std::sync::MutexGuard<'_, QpackState> {
        self.qpack.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub(crate) fn configure_qpack_decoder(&self, max_size: u64, max_blocked: u64) {
        self.qpack().configure_decoder(max_size, max_blocked);
    }

    pub(crate) fn configure_qpack_encoder(&self, max_size: u64, max_blocked: u64) {
        self.qpack().configure_encoder(max_size, max_blocked);
    }

    pub(crate) fn encode_headers<T, H>(
        &self,
        stream_id: u64,
        fields: T,
    ) -> Result<(Bytes, u64), EncoderError>
    where
        T: IntoIterator<Item = H>,
        H: AsRef<HeaderField>,
    {
        self.qpack().encode(stream_id, fields)
    }

    pub(crate) fn try_decode_headers(
        &self,
        encoded: &Bytes,
        stream_id: u64,
    ) -> Result<Decoded, DecoderError> {
        let mut cursor = &encoded[..];
        self.qpack().decode(&mut cursor, stream_id)
    }

    pub(crate) async fn decode_headers(
        &self,
        encoded: &Bytes,
        stream_id: u64,
    ) -> Result<Decoded, DecoderError> {
        loop {
            let before = self.qpack().decoder_total();
            match self.try_decode_headers(encoded, stream_id) {
                Err(DecoderError::MissingRefs(_)) => {}
                result => return result,
            }
            futures_util::future::poll_fn(|cx| {
                if self.qpack().decoder_total() != before {
                    return Poll::Ready(());
                }
                self.qpack_progress.register(cx.waker());
                if self.qpack().decoder_total() != before {
                    Poll::Ready(())
                } else {
                    Poll::Pending
                }
            })
            .await;
        }
    }

    pub(crate) fn register_qpack_waker(&self, waker: &std::task::Waker) {
        self.qpack_progress.register(waker);
    }

    pub(crate) fn on_encoder_stream(&self, read: &mut impl bytes::Buf) -> Result<(), DecoderError> {
        let result = self.qpack().on_encoder_recv(read);
        if result.is_ok() {
            self.qpack_progress.wake();
        }
        result
    }

    pub(crate) fn on_decoder_stream(&self, read: &mut impl bytes::Buf) -> Result<(), EncoderError> {
        self.qpack().on_decoder_recv(read)
    }

    pub(crate) fn take_qpack_out(&self) -> (Vec<u8>, Vec<u8>) {
        let mut qpack = self.qpack();
        (qpack.take_encoder_out(), qpack.take_decoder_out())
    }

    pub(crate) fn dynamic_blocks(&self) -> u64 {
        self.qpack().dynamic_blocks()
    }
}

impl ConnectionState for SharedState {
    fn shared_state(&self) -> &SharedState {
        self
    }
}

/// This trait can be implemented for all types which have a shared state
pub trait ConnectionState {
    /// Get the shared state
    fn shared_state(&self) -> &SharedState;
    /// Get the connection error if the connection is in error state because of another task
    ///
    /// Return the error as an Err variant if it is set in order to allow using ? in the calling function
    fn get_conn_error(&self) -> Option<ErrorOrigin> {
        self.shared_state().connection_error.get().cloned()
    }

    /// tries to set the connection error
    fn set_conn_error(&self, error: ErrorOrigin) -> ErrorOrigin {
        let err = self
            .shared_state()
            .connection_error
            .get_or_init(move || error);
        err.clone()
    }

    /// set the connection error and wake the connection
    fn set_conn_error_and_wake<T: Into<ErrorOrigin>>(&self, error: T) -> ErrorOrigin {
        let err = self.set_conn_error(error.into());
        self.waker().wake();
        err
    }

    /// Get the settings
    fn settings(&self) -> Cow<'_, Settings> {
        //= https://www.rfc-editor.org/rfc/rfc9114#section-7.2.4.2
        //# Each endpoint SHOULD use
        //# these initial values to send messages before the peer's SETTINGS
        //# frame has arrived, as packets carrying the settings can be lost or
        //# delayed.
        self.shared_state()
            .settings
            .get()
            .map(|s| Cow::Borrowed(s))
            .unwrap_or_default()
    }
    /// Set the connection to closing
    fn set_closing(&self) {
        self.shared_state()
            .closing
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }
    /// Check if the connection is closing
    fn is_closing(&self) -> bool {
        self.shared_state()
            .closing
            .load(std::sync::atomic::Ordering::Relaxed)
    }
    /// Set the settings
    fn set_settings(&self, settings: Settings) {
        self.shared_state()
            .configure_qpack_encoder(settings.qpack_max_table_capacity, settings.qpack_max_blocked_streams);
        let _ = self.shared_state().settings.set(settings);
    }

    /// Returns the waker for the connection
    fn waker(&self) -> &AtomicWaker {
        &self.shared_state().waker
    }
}
