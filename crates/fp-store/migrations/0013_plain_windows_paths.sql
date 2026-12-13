-- Windows: older versions stored folder paths in the verbatim form
-- (`\\?\C:\Users\…`, from std::fs::canonicalize). The rewrite to plain
-- `C:\Users\…` paths needs the same safety rules as the app (reserved
-- names, length), so it runs in Rust right after this script, in the same
-- transaction: see `migrations::plain_windows_paths`. Nothing to change in
-- the schema itself (and sqlite_stat1 from 0012 is left alone).
SELECT 1;
