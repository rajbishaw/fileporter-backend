#!/bin/sh
# Type-check and lint the whole workspace for Windows from a Mac or Linux box.
#
#   scripts/check-windows.sh            # cargo clippy -D warnings for x86_64-pc-windows-msvc
#   scripts/check-windows.sh check      # plain cargo check
#
# Needs: rustup target add x86_64-pc-windows-msvc
#
# Some dependencies (SQLite, BLAKE3, aws-lc, the Windows resource file) compile
# C code that needs Microsoft's headers. `cargo check` never links, so those
# build steps get stand-ins that only create empty output files. All Rust code,
# including every #[cfg(windows)] block, is fully type-checked. This does NOT
# produce a runnable Windows build: CI on windows-latest does that.
set -eu
mode="${1:-clippy}"
root="$(cd "$(dirname "$0")/.." && pwd)"
stub="$(mktemp -d)"
trap 'rm -rf "$stub"' EXIT

cat > "$stub/fakecc" <<'EOF'
#!/bin/sh
prev=""
for a in "$@"; do
  case "$a" in
    -out:*|/OUT:*|/out:*) : > "${a#*:}";;
    -Fo*|/Fo*) : > "${a#???}";;
  esac
  [ "$prev" = "-o" ] && : > "$a"
  case "$prev" in crs|cq) : > "$a";; esac
  prev="$a"
done
exit 0
EOF
cat > "$stub/llvm-rc" <<'EOF'
#!/bin/sh
case " $* " in *" /? "*) echo "OVERVIEW: Resource Converter (stand-in) --no-preprocess"; exit 0;; esac
prev=""
for a in "$@"; do
  [ "$prev" = "/fo" ] && : > "$a"
  case "$a" in /fo?*) : > "${a#/fo}";; esac
  prev="$a"
done
exit 0
EOF
chmod +x "$stub/fakecc" "$stub/llvm-rc"

export PATH="$stub:$PATH"
export CC_x86_64_pc_windows_msvc="$stub/fakecc"
export CXX_x86_64_pc_windows_msvc="$stub/fakecc"
export AR_x86_64_pc_windows_msvc="$stub/fakecc"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$root/target/windows-check}"

cd "$root"
case "$mode" in
  check) cargo check --locked --target x86_64-pc-windows-msvc --workspace --all-targets --all-features ;;
  *) cargo clippy --locked --target x86_64-pc-windows-msvc --workspace --all-targets --all-features -- -D warnings ;;
esac
