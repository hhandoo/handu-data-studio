//! GitHub sign-in (device flow) against a local stand-in over TLS.
//!
//! Ignored by default: it needs `scripts/github-device-flow-test-server.py`
//! (see docs/development/git-https-test.md). Set `HDS_TEST_DEVICE_URL` to
//! its address and `HDS_TEST_GIT_CA` to the test CA's PEM file, then run
//! with `--include-ignored`.

use std::fs;

use hds_core::NetworkPolicy;
use hds_git::Roots;
use hds_git::device::{DeviceFlow, Poll};

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("set {name}"))
}

fn flow(client: &str, pem: &[u8]) -> DeviceFlow {
    DeviceFlow::new(
        &env("HDS_TEST_DEVICE_URL"),
        client,
        NetworkPolicy::new(Default::default()),
        Roots::Pem(pem.to_vec()),
    )
    .expect("flow")
}

#[test]
#[ignore = "needs the local device-flow server (HDS_TEST_DEVICE_URL)"]
fn sign_in_waits_slows_down_and_gets_a_token() {
    let pem = fs::read(env("HDS_TEST_GIT_CA")).expect("ca");
    let f = flow("Iv1.test", &pem);
    let code = f.start().expect("code");
    assert_eq!(code.user_code, "WDJB-MJHT");
    assert_eq!(code.verification_uri, "https://github.com/login/device");
    assert_eq!(f.poll(&code.device_code).expect("1"), Poll::Pending);
    assert_eq!(
        f.poll(&code.device_code).expect("2"),
        Poll::SlowDown(std::time::Duration::from_secs(2))
    );
    match f.poll(&code.device_code).expect("3") {
        Poll::Token(t) => assert!(t.starts_with("gho_")),
        other => panic!("expected a token, got {other:?}"),
    }
    let e = f.poll("unknown").expect_err("unknown code");
    assert!(e.to_string().contains("incorrect_device_code"), "{e}");

    let denied = flow("denied", &pem);
    let c = denied.start().expect("code");
    assert_eq!(denied.poll(&c.device_code).expect("d"), Poll::Denied);
    let expired = flow("expired", &pem);
    let c = expired.start().expect("code");
    assert_eq!(expired.poll(&c.device_code).expect("e"), Poll::Expired);

    // A server whose certificate the app does not trust is refused.
    let e = flow("Iv1.test", b"").start().expect_err("untrusted");
    assert!(!e.to_string().is_empty());
}
