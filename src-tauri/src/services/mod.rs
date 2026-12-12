//! Long-running jobs, written against `Store` + `EventSink` so they run the
//! same in the app and in tests.

pub mod scan;
