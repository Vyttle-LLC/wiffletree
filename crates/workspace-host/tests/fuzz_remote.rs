//! Fuzz targets for what a peer reaches over the network: before it is authenticated (`open_`)
//! and as a paired device (`paired_`). Each runs against a real host on a free port, or against
//! the host's own functions. `docs/DEVELOPMENT.md` says how to run them for longer.
mod fuzz_support;
mod remote_support;

#[path = "fuzz_remote/cryptography.rs"]
mod cryptography;
#[path = "fuzz_remote/identity.rs"]
mod identity;
#[path = "fuzz_remote/paired.rs"]
mod paired;
#[path = "fuzz_remote/pairing.rs"]
mod pairing;
#[path = "fuzz_remote/paths.rs"]
mod paths;
#[path = "fuzz_remote/samples.rs"]
mod samples;
#[path = "fuzz_remote/transport.rs"]
mod transport;
#[path = "fuzz_remote/uploads.rs"]
mod uploads;

#[test]
fn the_runner_catches_planted_bugs() {
    fuzz_support::assert_the_runner_catches_planted_bugs();
}

/// Does nothing but in the process the test below runs.
#[test]
fn a_planted_end() {
    fuzz_support::planted_end();
}

#[test]
fn every_end_says_what_replays_it() {
    let _turn = fuzz_support::turn();
    fuzz_support::assert_every_end_says_what_replays_it();
}
