#![cfg(feature = "distributed")]
use vvf_execution::trust::{ManagedGroup, PeerState, PresentedIdentity, TrustRegistry};

fn identity(id: u8, credential: u8) -> PresentedIdentity {
    PresentedIdentity {
        node_id: [id; 16],
        credential_fingerprint: [credential; 32],
    }
}

#[test]
fn pairing_requires_token_and_pins_identity_then_revocation_is_immediate() {
    let mut trust = TrustRegistry::new(2, 2, 60_000, 0).unwrap();
    let node = identity(1, 7);
    let token = [9; 32];
    trust.begin_pairing(node, token, 30_000, 1).unwrap();
    assert_eq!(trust.pending_count(), 1);
    assert!(!trust.authorizes(node));
    assert!(trust.confirm_pairing(node, &[8; 32], 2).is_err());
    let pinned = trust.confirm_pairing(node, &token, 3).unwrap();
    assert_eq!(pinned.state, PeerState::Trusted);
    assert!(trust.authorizes(node));
    assert!(!trust.authorizes(identity(1, 8)));
    assert_eq!(trust.pending_count(), 0);
    assert!(trust.revoke(node.node_id, 4).unwrap());
    assert!(!trust.authorizes(node));
    assert_eq!(trust.peer(&node.node_id).unwrap().state, PeerState::Revoked);
    assert!(trust.begin_pairing(node, [3; 32], 100, 5).is_err());
    assert!(trust.forget_revoked(node.node_id, 6).unwrap());
    trust.begin_pairing(node, [3; 32], 100, 7).unwrap();
    trust.confirm_pairing(node, &[3; 32], 8).unwrap();
}

#[test]
fn expiry_capacity_replacement_and_monotonic_time_are_bounded() {
    let mut trust = TrustRegistry::new(1, 1, 10, 100).unwrap();
    assert!(TrustRegistry::new(0, 1, 10, 0).is_err());
    let a = identity(1, 1);
    let b = identity(2, 2);
    assert!(trust.begin_pairing(a, [1; 32], 11, 100).is_err());
    assert!(trust.begin_pairing(a, [0; 32], 10, 100).is_err());
    trust.begin_pairing(a, [1; 32], 10, 100).unwrap();
    assert!(trust.begin_pairing(b, [2; 32], 10, 100).is_err());
    assert!(trust.confirm_pairing(a, &[1; 32], 110).is_err());
    assert_eq!(trust.pending_count(), 0);
    trust.begin_pairing(a, [3; 32], 10, 110).unwrap();
    trust.confirm_pairing(a, &[3; 32], 111).unwrap();
    trust.begin_pairing(b, [4; 32], 10, 111).unwrap();
    assert!(trust.confirm_pairing(b, &[4; 32], 112).is_err());
    assert!(trust.peer(&b.node_id).is_none());
    assert!(trust.revoke(b.node_id, 111).is_err());
    assert!(!trust.revoke(b.node_id, 112).unwrap());
}

#[test]
fn replacing_pairing_invalidates_old_token_and_identity_binding() {
    let mut trust = TrustRegistry::new(3, 3, 100, 0).unwrap();
    let first = identity(1, 1);
    let second = identity(1, 2);
    trust.begin_pairing(first, [5; 32], 10, 0).unwrap();
    trust.begin_pairing(second, [6; 32], 10, 1).unwrap();
    assert!(trust.confirm_pairing(first, &[5; 32], 2).is_err());
    // A pairing token may only pin the credential whose handshake created it.
    assert!(
        trust
            .confirm_pairing(second, &[6; 32], 2)
            .unwrap()
            .credential_fingerprint
            == [2; 32]
    );
    assert!(trust.authorizes(second));
    assert!(!trust.authorizes(first));
}

#[test]
fn managed_group_is_explicit_and_idempotent() {
    let mut group = ManagedGroup::default();
    assert!(group.is_empty());
    assert!(group.insert([1; 16]));
    assert!(!group.insert([1; 16]));
    assert!(group.contains(&[1; 16]));
    assert!(group.remove(&[1; 16]));
    assert!(!group.contains(&[1; 16]));
}
