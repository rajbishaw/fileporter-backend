//! Opaque, prefixed IDs. The UI must treat them as opaque strings; the prefix
//! only makes logs and fixtures readable.

pub const SCAN: &str = "scan";
pub const FILE: &str = "file";
pub const FOLDER: &str = "fld";
pub const PLAN: &str = "plan";
pub const OPERATION: &str = "op";
pub const RULE: &str = "rule";
pub const DEVICE: &str = "dev";
pub const PAIRING: &str = "pair";
pub const TRANSFER: &str = "tx";
pub const ITEM: &str = "item";

/// New random ID such as `op-6f1c2a9e0b5d4e7f8a9b0c1d2e3f4a5b`.
pub fn new_id(prefix: &str) -> String {
    format!("{prefix}-{}", uuid::Uuid::new_v4().simple())
}

#[cfg(test)]
mod tests {
    #[test]
    fn ids_are_prefixed_and_unique() {
        let a = super::new_id(super::OPERATION);
        let b = super::new_id(super::OPERATION);
        assert!(a.starts_with("op-"));
        assert_ne!(a, b);
    }
}
