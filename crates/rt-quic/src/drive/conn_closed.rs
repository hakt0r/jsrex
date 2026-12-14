use super::*;

impl Driver {
    pub(crate) fn conn_closed(&self, handle: ConnectionHandle) -> bool {
        let Some(conn) = self.conns.get(&handle) else {
            return true;
        };
        loop {
            let event = conn.shared.borrow_mut().conn.poll();
            match event {
                Some(Event::ConnectionLost { .. }) => return true,
                Some(_) => continue,
                None => return conn.shared.borrow().conn.is_drained(),
            }
        }
    }
    pub(crate) fn transmit(&mut self) -> io::Result<()> {
        let handles: Vec<ConnectionHandle> = self.conns.keys().copied().collect();
        for &handle in &handles {
            self.transmit_conn(handle)?;
        }
        for handle in handles {
            self.drain_endpoint_events(handle);
        }
        Ok(())
    }
    pub(crate) fn transmit_conn(&mut self, handle: ConnectionHandle) -> io::Result<()> {
        loop {
            if !self.endpoint.can_send() {
                return Ok(());
            }
            let now = self.now;
            self.tx_buf.clear();
            let transmit = match self.conns.get(&handle) {
                Some(conn) => conn
                    .shared
                    .borrow_mut()
                    .conn
                    .poll_transmit(now, 1, &mut self.tx_buf),
                None => return Ok(()),
            };
            let Some(t) = transmit else {
                return Ok(());
            };
            if t.size == 0 {
                return Ok(());
            }
            self.endpoint.send(t.destination, &self.tx_buf[..t.size])?;
        }
    }
    pub(crate) fn reap(&mut self) {
        self.conns.retain(|_, conn| !conn.dead);
        if let Kind::Client(side) = &self.kind {
            if self.conns.is_empty() {
                side.fail(CLIENT_CLOSED);
            }
        }
    }
}
