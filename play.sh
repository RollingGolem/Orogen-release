#!/usr/bin/env bash
# Fetches what is missing, builds Orogen if anything changed, then opens it. Arguments go to the game; see README.md. `play.sh build` only builds.
set -o pipefail
cd "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")" || exit
export PATH="$HOME/.cargo/bin:$PATH"
mkdir -p target
# The program is dated to when its build began, so that a source saved since is newer.
build() {
    ./share.py get
    touch target/began && cargo build --release --quiet && cp target/release/orogen target/orogen.new &&
        touch -r target/began target/orogen.new && mv target/orogen.new target/orogen
}
[[ $1 == build ]] && { build; exit; }
log=target/play.log
{ build && target/orogen "$@"; } 2>&1 | tee "$log" && exit

# Opened from a file manager there is no terminal to read.
status=$?
[[ -t 1 ]] || notify-send -a Orogen "Orogen stopped" "$(tail -n 4 "$log")"
exit $status
