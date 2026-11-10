use std::io;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const LEASE_KEY: &[u8] = b"\x00jsrex/lease";
pub(crate) const META_PREFIX: &[u8] = b"\x00jsrex/";
const RECORD_VERSION: u8 = 1;
const GRANT: u8 = 1;
const RENEW: u8 = 2;
const RELEASE: u8 = 3;
const HEADER_LEN: usize = 30;
const MAX_OWNER_LEN: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaseKind {
    Grant,
    Renew,
    Release,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LeaseRecord {
    pub kind: LeaseKind,
    pub owner: String,
    pub epoch: u64,
    pub ttl: Duration,
    pub expires_at: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lease {
    pub owner: String,
    pub epoch: u64,
    pub ttl: Duration,
    pub expires_in: Duration,
    pub expires_at: u64,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct LeaseState {
    epoch: u64,
    active: Option<Active>,
}

#[derive(Clone, Debug)]
struct Active {
    owner: String,
    epoch: u64,
    ttl: Duration,
    expires_at: SystemTime,
}

impl LeaseRecord {
    pub fn grant(owner: impl Into<String>, epoch: u64, ttl: Duration, expires_at: u64) -> Self {
        Self {
            kind: LeaseKind::Grant,
            owner: owner.into(),
            epoch,
            ttl,
            expires_at,
        }
    }

    pub fn renew(owner: impl Into<String>, epoch: u64, ttl: Duration, expires_at: u64) -> Self {
        Self {
            kind: LeaseKind::Renew,
            owner: owner.into(),
            epoch,
            ttl,
            expires_at,
        }
    }

    pub fn release(owner: impl Into<String>, epoch: u64) -> Self {
        Self {
            kind: LeaseKind::Release,
            owner: owner.into(),
            epoch,
            ttl: Duration::ZERO,
            expires_at: 0,
        }
    }

    pub fn encode(&self) -> io::Result<Vec<u8>> {
        self.check_values()?;
        let owner = self.owner.as_bytes();
        let owner_len =
            u32::try_from(owner.len()).map_err(|_| invalid_record("lease owner too long"))?;
        let mut out = Vec::with_capacity(HEADER_LEN + owner.len());
        out.push(RECORD_VERSION);
        out.push(kind_code(self.kind));
        out.extend_from_slice(&self.epoch.to_le_bytes());
        out.extend_from_slice(&self.expires_at.to_le_bytes());
        out.extend_from_slice(&millis_u64(self.ttl)?.to_le_bytes());
        out.extend_from_slice(&owner_len.to_le_bytes());
        out.extend_from_slice(owner);
        Ok(out)
    }

    pub fn decode(bytes: &[u8]) -> io::Result<Self> {
        if bytes.len() < HEADER_LEN {
            return Err(invalid_record("truncated lease record"));
        }
        if bytes[0] != RECORD_VERSION {
            return Err(invalid_record(&format!(
                "unsupported lease record version {} (supported: {RECORD_VERSION})",
                bytes[0]
            )));
        }
        let kind = kind_from(bytes[1])?;
        let epoch = u64_at(bytes, 2)?;
        let expires_at = u64_at(bytes, 10)?;
        let ttl = Duration::from_millis(u64_at(bytes, 18)?);
        let owner_len = usize::try_from(u32_at(bytes, 26)?)
            .map_err(|_| invalid_record("owner length overflow"))?;
        if owner_len == 0 || owner_len > MAX_OWNER_LEN {
            return Err(invalid_record("invalid lease owner length"));
        }
        if bytes.len() != HEADER_LEN + owner_len {
            return Err(invalid_record("trailing or missing lease record bytes"));
        }
        let owner = std::str::from_utf8(&bytes[HEADER_LEN..])
            .map_err(|_| invalid_record("lease owner is not UTF-8"))?
            .to_string();
        let record = Self {
            kind,
            owner,
            epoch,
            ttl,
            expires_at,
        };
        record.check_values()?;
        Ok(record)
    }

    fn check_values(&self) -> io::Result<()> {
        if self.owner.is_empty() {
            return Err(invalid_record("lease owner must not be empty"));
        }
        if self.epoch == 0 {
            return Err(invalid_record("lease epoch must be positive"));
        }
        match self.kind {
            LeaseKind::Release if self.ttl != Duration::ZERO || self.expires_at != 0 => {
                Err(invalid_record("release record carries a deadline"))
            }
            LeaseKind::Release => Ok(()),
            _ if self.ttl.is_zero() || self.expires_at == 0 => {
                Err(invalid_record("lease record needs a ttl and deadline"))
            }
            _ => Ok(()),
        }
    }

    fn expires_at_time(&self) -> io::Result<SystemTime> {
        UNIX_EPOCH
            .checked_add(Duration::from_millis(self.expires_at))
            .ok_or_else(|| invalid_record("lease deadline overflow"))
    }
}

impl LeaseState {
    pub(crate) fn epoch(&self) -> u64 {
        self.epoch
    }

    pub(crate) fn acquire(
        &mut self,
        owner: &str,
        ttl: Duration,
        now: SystemTime,
    ) -> io::Result<(Lease, LeaseRecord)> {
        check_request(owner, ttl)?;
        match self.live(now) {
            Some(active) if active.owner == owner => active.renew(ttl, now),
            Some(_) => Err(held()),
            None => self.grant(owner, ttl, now),
        }
    }

    pub(crate) fn renew(
        &mut self,
        owner: &str,
        epoch: u64,
        ttl: Duration,
        now: SystemTime,
    ) -> io::Result<(Lease, LeaseRecord)> {
        check_request(owner, ttl)?;
        let active = self.live(now).ok_or_else(no_lease)?;
        active.verify(owner, epoch)?;
        active.renew(ttl, now)
    }

    pub(crate) fn release(
        &mut self,
        owner: &str,
        epoch: u64,
        now: SystemTime,
    ) -> io::Result<LeaseRecord> {
        self.verify(owner, epoch, now)?;
        self.active = None;
        Ok(LeaseRecord::release(owner, epoch))
    }

    pub(crate) fn observe(&mut self, now: SystemTime) -> Option<Lease> {
        self.live(now).map(|active| active.snapshot(now))
    }

    pub(crate) fn verify(&mut self, owner: &str, epoch: u64, now: SystemTime) -> io::Result<()> {
        let active = self.live(now).ok_or_else(no_lease)?;
        active.verify(owner, epoch)
    }

    pub(crate) fn apply_record(&mut self, record: &LeaseRecord) -> io::Result<()> {
        if record.epoch < self.epoch {
            return Err(stale_record());
        }
        if record.epoch > self.epoch {
            return self.apply_new(record);
        }
        self.apply_current(record)
    }

    pub(crate) fn restore(&mut self, record: Option<&LeaseRecord>) -> io::Result<()> {
        let Some(record) = record else {
            return Ok(());
        };
        self.epoch = self.epoch.max(record.epoch);
        self.active = active_from(record)?;
        Ok(())
    }

    fn grant(
        &mut self,
        owner: &str,
        ttl: Duration,
        now: SystemTime,
    ) -> io::Result<(Lease, LeaseRecord)> {
        let epoch = self.epoch.checked_add(1).ok_or_else(overflow)?;
        let active = Active::new(owner.to_string(), epoch, ttl, now)?;
        let lease = active.snapshot(now);
        let record = LeaseRecord::grant(owner, epoch, ttl, lease.expires_at);
        self.epoch = epoch;
        self.active = Some(active);
        Ok((lease, record))
    }

    fn apply_new(&mut self, record: &LeaseRecord) -> io::Result<()> {
        self.epoch = record.epoch;
        self.active = active_from(record)?;
        Ok(())
    }

    fn apply_current(&mut self, record: &LeaseRecord) -> io::Result<()> {
        match record.kind {
            LeaseKind::Release => self.apply_release(record),
            _ => self.apply_hold(record),
        }
    }

    fn apply_release(&mut self, record: &LeaseRecord) -> io::Result<()> {
        match &self.active {
            None => Ok(()),
            Some(active) if active.owner == record.owner => {
                self.active = None;
                Ok(())
            }
            Some(_) => Err(stale_record()),
        }
    }

    fn apply_hold(&mut self, record: &LeaseRecord) -> io::Result<()> {
        match &self.active {
            Some(active) if active.owner != record.owner => return Err(stale_record()),
            Some(_) => {}
            None => return Err(stale_record()),
        }
        self.active = active_from(record)?;
        Ok(())
    }

    fn live(&mut self, now: SystemTime) -> Option<&mut Active> {
        self.active
            .as_mut()
            .filter(|active| now < active.expires_at)
    }
}

impl Active {
    fn new(owner: String, epoch: u64, ttl: Duration, now: SystemTime) -> io::Result<Self> {
        let expires_at = now.checked_add(ttl).ok_or_else(overflow)?;
        Ok(Self {
            owner,
            epoch,
            ttl,
            expires_at,
        })
    }

    fn verify(&self, owner: &str, epoch: u64) -> io::Result<()> {
        if self.owner == owner && self.epoch == epoch {
            return Ok(());
        }
        Err(stale())
    }

    fn renew(&mut self, ttl: Duration, now: SystemTime) -> io::Result<(Lease, LeaseRecord)> {
        self.ttl = ttl;
        self.expires_at = now.checked_add(ttl).ok_or_else(overflow)?;
        let lease = self.snapshot(now);
        let record = LeaseRecord::renew(&self.owner, self.epoch, ttl, lease.expires_at);
        Ok((lease, record))
    }

    fn snapshot(&self, now: SystemTime) -> Lease {
        Lease {
            owner: self.owner.clone(),
            epoch: self.epoch,
            ttl: self.ttl,
            expires_in: self
                .expires_at
                .duration_since(now)
                .unwrap_or(Duration::ZERO),
            expires_at: millis_since_epoch(self.expires_at),
        }
    }
}

fn active_from(record: &LeaseRecord) -> io::Result<Option<Active>> {
    match record.kind {
        LeaseKind::Release => Ok(None),
        _ => Ok(Some(Active {
            owner: record.owner.clone(),
            epoch: record.epoch,
            ttl: record.ttl,
            expires_at: record.expires_at_time()?,
        })),
    }
}

fn check_request(owner: &str, ttl: Duration) -> io::Result<()> {
    if owner.is_empty() {
        return Err(invalid_input("lease owner must not be empty"));
    }
    if ttl.is_zero() {
        return Err(invalid_input("lease ttl must be greater than zero"));
    }
    Ok(())
}

pub(crate) fn is_reserved(key: &[u8]) -> bool {
    key.starts_with(META_PREFIX)
}

fn kind_code(kind: LeaseKind) -> u8 {
    match kind {
        LeaseKind::Grant => GRANT,
        LeaseKind::Renew => RENEW,
        LeaseKind::Release => RELEASE,
    }
}

fn kind_from(code: u8) -> io::Result<LeaseKind> {
    match code {
        GRANT => Ok(LeaseKind::Grant),
        RENEW => Ok(LeaseKind::Renew),
        RELEASE => Ok(LeaseKind::Release),
        _ => Err(invalid_record(&format!("unknown lease record kind {code}"))),
    }
}

fn u64_at(bytes: &[u8], at: usize) -> io::Result<u64> {
    let end = at
        .checked_add(8)
        .ok_or_else(|| invalid_record("lease record offset overflow"))?;
    let chunk = bytes
        .get(at..end)
        .ok_or_else(|| invalid_record("truncated lease record"))?;
    let array = <[u8; 8]>::try_from(chunk).map_err(|_| invalid_record("truncated lease record"))?;
    Ok(u64::from_le_bytes(array))
}

fn u32_at(bytes: &[u8], at: usize) -> io::Result<u32> {
    let end = at
        .checked_add(4)
        .ok_or_else(|| invalid_record("lease record offset overflow"))?;
    let chunk = bytes
        .get(at..end)
        .ok_or_else(|| invalid_record("truncated lease record"))?;
    let array = <[u8; 4]>::try_from(chunk).map_err(|_| invalid_record("truncated lease record"))?;
    Ok(u32::from_le_bytes(array))
}

fn millis_since_epoch(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map(|duration| u64::try_from(duration.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

fn millis_u64(duration: Duration) -> io::Result<u64> {
    u64::try_from(duration.as_millis()).map_err(|_| invalid_record("lease ttl too large"))
}

fn held() -> io::Error {
    io::Error::new(
        io::ErrorKind::AlreadyExists,
        "rt-cells: cell already has a live lease",
    )
}

fn no_lease() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "rt-cells: cell has no live lease",
    )
}

fn stale() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "rt-cells: stale lease owner or epoch",
    )
}

fn stale_record() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "rt-cells: stale lease record")
}

fn overflow() -> io::Error {
    io::Error::other("rt-cells: lease deadline overflow")
}

fn invalid_record(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("rt-cells: {message}"))
}

fn invalid_input(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, format!("rt-cells: {message}"))
}
