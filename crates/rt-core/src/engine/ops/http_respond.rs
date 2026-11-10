use std::io;

use deno_core::op2;
use deno_core::OpState;

use super::super::RuntimeState;
use super::http::unknown_http_server;

/// `op_http_respond` — submit an HTTPS server's JS handler responses, in dispatch
/// order, from the one flat batch `js/rt/http/flush.js` builds. Responses are
/// encrypted into the transmit arena and sent on the ring.
#[op2(fast)]
pub(crate) fn op_http_respond(
    state: &mut OpState,
    server: u32,
    #[buffer] batch: &[u8],
) -> Result<(), io::Error> {
    let rt = &mut *state.borrow_mut::<RuntimeState>();
    let released = {
        let Some(http) = rt.http_servers.get_mut(&server) else {
            return Err(unknown_http_server(server));
        };
        http.respond_wire(batch)?
    };
    for arena in released {
        rt.http_pinned.remove(&arena);
    }
    Ok(())
}
