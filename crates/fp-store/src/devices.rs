//! Paired (trusted) devices. Discovered-but-unpaired devices live only in
//! memory; a row here means the user approved pairing and the device's
//! certificate is pinned (the row's `id` is derived from it).

use fp_core::dto::Os;
use rusqlite::{params, OptionalExtension, Row};

use crate::{Store, StoreResult};

#[derive(Debug, Clone, PartialEq)]
pub struct DeviceRecord {
    /// Certificate-derived device ID: the pin.
    pub id: String,
    pub name: String,
    pub os: Os,
    pub os_version: Option<String>,
    /// Short display fingerprint.
    pub fingerprint: String,
    pub trusted_at: String,
    pub last_seen_at: Option<String>,
    /// Last known listening address, "ip:port".
    pub last_address: Option<String>,
}

fn os_str(os: Os) -> &'static str {
    match os {
        Os::Macos => "macos",
        Os::Windows => "windows",
        Os::Linux => "linux",
    }
}

fn os_parse(s: &str) -> Os {
    match s {
        "windows" => Os::Windows,
        "linux" => Os::Linux,
        _ => Os::Macos,
    }
}

const COLS: &str = "id, name, os, os_version, fingerprint, trusted_at, last_seen_at, last_address";

impl DeviceRecord {
    fn from_row(r: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: r.get(0)?,
            name: r.get(1)?,
            os: os_parse(&r.get::<_, String>(2)?),
            os_version: r.get(3)?,
            fingerprint: r.get(4)?,
            trusted_at: r.get(5)?,
            last_seen_at: r.get(6)?,
            last_address: r.get(7)?,
        })
    }
}

impl Store {
    /// Record a device as trusted (after both users approved pairing).
    /// Re-pairing an already trusted device refreshes its details.
    pub fn device_trust(&self, d: &DeviceRecord) -> StoreResult<()> {
        self.conn().execute(
            "INSERT INTO devices(id, name, os, os_version, fingerprint, trusted_at, last_seen_at, last_address)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(id) DO UPDATE SET name = excluded.name, os = excluded.os,
               os_version = excluded.os_version, fingerprint = excluded.fingerprint,
               trusted_at = excluded.trusted_at, last_seen_at = excluded.last_seen_at,
               last_address = COALESCE(excluded.last_address, devices.last_address)",
            params![
                d.id,
                d.name,
                os_str(d.os),
                d.os_version,
                d.fingerprint,
                d.trusted_at,
                d.last_seen_at,
                d.last_address
            ],
        )?;
        Ok(())
    }

    pub fn device_get(&self, id: &str) -> StoreResult<Option<DeviceRecord>> {
        Ok(self
            .read()
            .query_row(
                &format!("SELECT {COLS} FROM devices WHERE id = ?1 AND trusted_at IS NOT NULL"),
                params![id],
                DeviceRecord::from_row,
            )
            .optional()?)
    }

    /// Trusted devices, by name.
    pub fn devices_trusted(&self) -> StoreResult<Vec<DeviceRecord>> {
        let conn = self.read();
        let mut stmt = conn.prepare(&format!(
            "SELECT {COLS} FROM devices WHERE trusted_at IS NOT NULL ORDER BY name COLLATE NOCASE, id"
        ))?;
        let rows = stmt
            .query_map([], DeviceRecord::from_row)?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Update what we know about a trusted device after seeing it. No-op for
    /// devices that aren't trusted.
    pub fn device_seen(
        &self,
        id: &str,
        name: &str,
        address: Option<&str>,
        seen_at: &str,
    ) -> StoreResult<()> {
        self.conn().execute(
            "UPDATE devices SET name = ?2, last_seen_at = ?4,
               last_address = COALESCE(?3, last_address) WHERE id = ?1",
            params![id, name, address, seen_at],
        )?;
        Ok(())
    }

    /// Forget a device (unpair). Returns false if it wasn't trusted.
    pub fn device_forget(&self, id: &str) -> StoreResult<bool> {
        Ok(self
            .conn()
            .execute("DELETE FROM devices WHERE id = ?1", params![id])?
            > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(id: &str, name: &str) -> DeviceRecord {
        DeviceRecord {
            id: id.into(),
            name: name.into(),
            os: Os::Windows,
            os_version: Some("11".into()),
            fingerprint: "AAAA BBBB".into(),
            trusted_at: "2026-01-01T00:00:00Z".into(),
            last_seen_at: None,
            last_address: Some("10.0.0.2:47800".into()),
        }
    }

    #[test]
    fn trust_seen_forget() {
        let s = Store::open_in_memory().unwrap();
        s.device_trust(&rec("b", "Zed PC")).unwrap();
        s.device_trust(&rec("a", "alpha")).unwrap();
        let all = s.devices_trusted().unwrap();
        assert_eq!(
            all.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(),
            ["alpha", "Zed PC"]
        );
        assert_eq!(all[1].os, Os::Windows);

        s.device_seen("b", "Zed's PC", None, "2026-02-01T00:00:00Z")
            .unwrap();
        let b = s.device_get("b").unwrap().unwrap();
        assert_eq!(b.name, "Zed's PC");
        assert_eq!(
            b.last_address.as_deref(),
            Some("10.0.0.2:47800"),
            "kept when not given"
        );

        // Re-pairing without an address keeps the old one.
        let mut again = rec("b", "Zed PC");
        again.last_address = None;
        s.device_trust(&again).unwrap();
        assert!(s.device_get("b").unwrap().unwrap().last_address.is_some());

        assert!(s.device_forget("b").unwrap());
        assert!(!s.device_forget("b").unwrap());
        assert!(s.device_get("b").unwrap().is_none());
    }
}
