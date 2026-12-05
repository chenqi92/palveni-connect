//! Joining an account by code, over HTTP: the short code counts only on the
//! node's network, the full code from anywhere, and a used code tells other
//! accounts that it is taken. The control server runs as if behind a
//! reverse proxy, so each request can come from the address its
//! `X-Forwarded-For` names.

#![allow(clippy::unwrap_used, clippy::panic)]

mod common;

use common::*;
use palveni_connect_client::{ClientError, ControlApi};
use palveni_connect_node::control::ControlClient;
use palveni_connect_node::enroll;
use palveni_connect_proto::SecretIdentity;
use palveni_connect_proto::api::{
    Challenge, DeviceView, EnrollPoll, EnrollStart, EnrollStarted, EnrollStatus, ErrorBody,
    NodeCredentials,
};
use palveni_connect_proto::proof::{ProofPurpose, sign_proof};
use palveni_connect_server::config::RelaysConfig;

const HOME: &str = "203.0.113.7";
const AWAY: &str = "198.51.100.7";

/// A node at `address` starts the code flow.
async fn start_from(world: &World, address: &str) -> EnrollStarted {
    let http = reqwest::Client::new();
    let challenge: Challenge = http
        .post(format!("{}/v1/enroll/challenge", world.url()))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let identity = SecretIdentity::generate().unwrap();
    let request = EnrollStart {
        endpoint_id: identity.public(),
        name: "nas".into(),
        platform: None,
        signature: sign_proof(&identity, ProofPurpose::EnrollNode, &challenge.challenge),
        challenge: challenge.challenge,
    };
    http.post(format!("{}/v1/enroll/start", world.url()))
        .header("X-Forwarded-For", address)
        .json(&request)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap()
}

/// `account` approves `code` from `address`: the node, or the status and
/// error code of the answer.
async fn approve_from(
    world: &World,
    account: &ControlApi,
    code: &str,
    address: &str,
) -> Result<DeviceView, (u16, String)> {
    let response = reqwest::Client::new()
        .post(format!("{}/v1/enroll/approve", world.url()))
        .bearer_auth(account.session_token().unwrap())
        .header("X-Forwarded-For", address)
        .json(&serde_json::json!({ "userCode": code }))
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    if response.status().is_success() {
        Ok(response.json().await.unwrap())
    } else {
        let body: ErrorBody = response.json().await.unwrap();
        Err((status, body.error))
    }
}

async fn credentials(world: &World, started: &EnrollStarted) -> NodeCredentials {
    let result = ControlClient::new(&world.url())
        .unwrap()
        .enroll_poll(&EnrollPoll {
            enroll_id: started.enroll_id.clone(),
            poll_secret: started.poll_secret.clone(),
        })
        .await
        .unwrap();
    assert_eq!(result.status, EnrollStatus::Approved);
    result.credentials.unwrap()
}

fn short(started: &EnrollStarted) -> &str {
    &started.user_code[..9]
}

/// The full code with its last symbol changed.
fn one_off(code: &str) -> String {
    let (head, last) = code.split_at(code.len() - 1);
    format!("{head}{}", if last == "A" { "B" } else { "A" })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_node_on_the_same_network_joins_with_the_first_eight_symbols() {
    let world = World::behind_proxy(both_relays()).await;
    let alice = world.user("alice", false).await;
    // The node and the app both reach the server from this machine.
    let control = ControlClient::new(&world.url()).unwrap();
    let identity = SecretIdentity::generate().unwrap();
    let (shown, code) = tokio::sync::oneshot::channel();
    let node = tokio::spawn(async move {
        enroll::with_code(&control, &identity, "attic", move |started| {
            let _ = shown.send(started.user_code.clone());
        })
        .await
    });
    let code = within("the node shows its code", code).await.unwrap();
    assert_eq!(code.len(), 19);
    let view = alice.approve_node(&code[..9].to_lowercase()).await.unwrap();
    assert_eq!(view.name, "attic");
    let credentials = within("the node is approved", node).await.unwrap().unwrap();
    // What the node prints, so its operator can check whose account it is.
    assert_eq!(credentials.owner_name, "alice");
    assert_eq!(credentials.device_id, view.id);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_short_code_from_another_network_is_refused() {
    let world = World::behind_proxy(both_relays()).await;
    let alice = world.user("alice", false).await;
    let mallory = world.user("mallory", false).await;

    let started = start_from(&world, HOME).await;
    // Mallory guessed or saw the short code but is elsewhere.
    for address in [AWAY, "203.0.113.8", "2001:db8::7"] {
        assert_eq!(
            approve_from(&world, &mallory, short(&started), address).await,
            Err((403, "different_network".to_owned())),
            "{address}"
        );
    }
    // So is Alice through her app here (127.0.0.1); the client tells it apart.
    match alice.approve_node(short(&started)).await {
        Err(ClientError::DifferentNetwork(message)) => {
            assert!(message.contains("full code"), "{message}");
        }
        other => panic!("expected a different-network answer, got {other:?}"),
    }
    // At home it works.
    approve_from(&world, &alice, &short(&started).to_lowercase(), HOME)
        .await
        .unwrap();
    assert_eq!(credentials(&world, &started).await.owner_name, "alice");

    // IPv6: the same /64 counts, another does not.
    let started = start_from(&world, "2001:db8:1:2::10").await;
    assert_eq!(
        approve_from(&world, &alice, short(&started), "2001:db8:1:3::10").await,
        Err((403, "different_network".to_owned()))
    );
    approve_from(&world, &alice, short(&started), "2001:db8:1:2:aaaa::1")
        .await
        .unwrap();

    // An IPv4 address written as IPv6 is that IPv4 address.
    let started = start_from(&world, "::ffff:203.0.113.50").await;
    approve_from(&world, &alice, short(&started), "203.0.113.50")
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_full_code_works_from_anywhere_and_a_used_code_says_so() {
    let world = World::behind_proxy(both_relays()).await;
    let alice = world.user("alice", false).await;
    let bob = world.user("bob", false).await;
    let started = start_from(&world, HOME).await;

    // One symbol off: unknown, as if there were no such code.
    assert!(matches!(
        alice.approve_node(&one_off(&started.user_code)).await,
        Err(ClientError::NotFound)
    ));
    // The right one, typed carelessly, from another network.
    let typed = started.user_code.to_lowercase().replace('-', " ");
    let view = alice.approve_node(&typed).await.unwrap();

    // Alice again, in either form: the same node (a retried request).
    assert_eq!(
        alice.approve_node(&started.user_code).await.unwrap().id,
        view.id
    );
    assert_eq!(
        approve_from(&world, &alice, short(&started), HOME)
            .await
            .unwrap()
            .id,
        view.id
    );
    // Bob, in either form and from anywhere: taken.
    assert_eq!(
        approve_from(&world, &bob, short(&started), HOME).await,
        Err((409, "code_used".to_owned()))
    );
    match bob.approve_node(&started.user_code).await {
        Err(ClientError::CodeUsed(message)) => {
            assert!(message.contains("not you"), "{message}");
        }
        other => panic!("expected a used-code answer, got {other:?}"),
    }
    // The node learns whose account it joined.
    assert_eq!(credentials(&world, &started).await.owner_name, "alice");
    assert_eq!(alice.nodes().await.unwrap().len(), 1);
    assert!(bob.nodes().await.unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn full_codes_count_against_the_same_limits() {
    let world = World::behind_proxy(RelaysConfig::default()).await;
    let carol = world.user("carol", false).await;
    let dave = world.user("dave", false).await;
    let started = start_from(&world, HOME).await;
    let wrong = one_off(&started.user_code);
    // Ten misses per account in ten minutes.
    for _ in 0..10 {
        assert!(matches!(
            carol.approve_node(&wrong).await,
            Err(ClientError::NotFound)
        ));
    }
    assert!(matches!(
        carol.approve_node(&started.user_code).await,
        Err(ClientError::Api { status: 429, .. })
    ));
    // Others are not held back by Carol's misses.
    dave.approve_node(&started.user_code).await.unwrap();
}
