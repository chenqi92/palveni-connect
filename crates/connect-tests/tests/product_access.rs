//! Product access follows a signed-in account across owned and shared nodes.
#![allow(clippy::unwrap_used)]

mod common;

use common::*;
use palveni_connect_client::{ClientError, ControlApi};
use palveni_connect_proto::api::{GrantRequest, ShareRequest};
use palveni_connect_proto::ticket::TicketClaims;
use palveni_connect_proto::time::unix_now;
use palveni_connect_proto::{SecretIdentity, ServiceScope, verify_grant};
use palveni_connect_server::config::{ApiConfig, Config, IdentityProvider, InternalConfig};
use palveni_connect_server::{ConnectServer, ops};
use reqwest::StatusCode;
use serde_json::json;

const PROVIDER: &str = "palveni";
const ISSUER: &str = "https://palveni.com";
const AUDIENCE: &str = "connect.palveni.com";
const SUBJECT: &str = "site-user-1";

async fn start(key: &SecretIdentity) -> World {
    init_tracing();
    let dir = tempfile::tempdir().unwrap();
    let bind = "127.0.0.1:0".parse().unwrap();
    let config = Config {
        data_dir: dir.path().join("server"),
        api: ApiConfig {
            bind,
            ..ApiConfig::default()
        },
        relay: both_relays(),
        identity_providers: vec![IdentityProvider {
            id: PROVIDER.into(),
            public_key: key.public(),
            issuer: Some(ISSUER.into()),
            audience: AUDIENCE.into(),
            allow_signup: true,
            relay_from_ticket: false,
            channel: None,
            app_channels: Default::default(),
        }],
        internal: Some(InternalConfig {
            bind,
            allow: vec!["127.0.0.0/8".parse().unwrap()],
        }),
    };
    let server = ConnectServer::start(config).await.unwrap();
    World { dir, server }
}

async fn sign_in(world: &World, key: &SecretIdentity, app: Option<&str>) -> ControlApi {
    let now = unix_now();
    let ticket = TicketClaims {
        iss: ISSUER.into(),
        aud: AUDIENCE.into(),
        sub: SUBJECT.into(),
        iat: now,
        exp: now + 300,
        jti: app.unwrap_or("legacy").into(),
        app: app.map(str::to_owned),
        plan: None,
        tier: None,
        relay: None,
    }
    .sign(key, Some("1"))
    .unwrap();
    let api = ControlApi::new(&world.url()).unwrap();
    api.exchange(PROVIDER, &ticket).await.unwrap();
    api
}

async fn register(api: &ControlApi) -> GrantRequest {
    let device = api
        .register_device(&SecretIdentity::generate().unwrap(), "phone", Some("ios"))
        .await
        .unwrap();
    GrantRequest {
        device_id: device.id,
        services: None,
    }
}

#[track_caller]
fn assert_denied(result: Result<palveni_connect_proto::api::GrantReply, ClientError>) {
    assert!(matches!(result, Err(ClientError::Forbidden(_))));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn product_policy_limits_grants_on_owned_and_shared_nodes() {
    let key = SecretIdentity::generate().unwrap();
    let world = start(&key).await;
    let token = world
        .server
        .store()
        .call_blocking(|c| ops::internal::create_token(c, "site", unix_now()))
        .unwrap()
        .1;
    let internal = world.server.internal_addr().unwrap();
    let apps = format!("http://{internal}/internal/v1/identities/{PROVIDER}/{SUBJECT}/apps");
    let site = reqwest::Client::new();
    let set_access = async |app: &str, enabled: bool, expires: Option<u64>| {
        let response = site
            .put(format!("{apps}/{app}"))
            .bearer_auth(&token)
            .header("X-Palveni-Actor", "admin-42")
            .json(&json!({"enabled": enabled, "expiresAt": expires}))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
    };

    let music = sign_in(&world, &key, Some("primuse")).await;
    let video = sign_in(&world, &key, Some("viozi")).await;
    let legacy = sign_in(&world, &key, None).await;
    let user = music.me().await.unwrap();
    assert_eq!(video.me().await.unwrap().id, user.id);
    assert_eq!(legacy.me().await.unwrap().id, user.id);
    let music_device = register(&music).await;
    let video_device = register(&video).await;
    let legacy_device = register(&legacy).await;
    let local = world.user("local", false).await;
    let local_device = register(&local).await;
    let own = home_node(&world, &music, vec![echo_service().await]).await;
    let shared = home_node(&world, &local, vec![echo_service().await]).await;
    let share_end = unix_now() + 240;
    local
        .share(
            &shared.id,
            &ShareRequest {
                username: user.username,
                services: ServiceScope::only(["echo"]),
                expires_at: Some(share_end),
            },
        )
        .await
        .unwrap();

    // No policy yet. Older tickets work, but two signed apps cannot swap devices.
    legacy.grant(&own.id, &legacy_device).await.unwrap();
    video.grant(&shared.id, &video_device).await.unwrap();
    assert_denied(music.grant(&own.id, &video_device).await);

    let product_end = unix_now() + 120;
    set_access("primuse", true, Some(product_end)).await;
    for node in [&own, &shared] {
        let reply = music.grant(&node.id, &music_device).await.unwrap();
        let claims = verify_grant(&reply.grant, &world.server.server_key()).unwrap();
        assert_eq!(claims.exp, product_end);
        assert_eq!(reply.expires_at, product_end);
        assert_eq!(claims.node_device, node.id);
        assert_eq!(claims.user, user.id);
        assert_eq!(claims.is_owner, node.id == own.id);
        assert_denied(video.grant(&node.id, &video_device).await);
        assert_denied(legacy.grant(&node.id, &legacy_device).await);
    }
    assert_denied(legacy.grant(&own.id, &music_device).await);
    assert_denied(music.grant(&own.id, &legacy_device).await);

    // Both products are enabled, while the shared node still limits scope and time.
    set_access("viozi", true, None).await;
    let reply = video.grant(&shared.id, &video_device).await.unwrap();
    let claims = verify_grant(&reply.grant, &world.server.server_key()).unwrap();
    assert_eq!(claims.exp, share_end);
    assert_eq!(claims.services, ServiceScope::only(["echo"]));
    assert_denied(video.grant(&shared.id, &music_device).await);
    assert_denied(music.grant(&shared.id, &video_device).await);

    set_access("primuse", true, Some(unix_now() - 1)).await;
    assert_denied(music.grant(&own.id, &music_device).await);
    video.grant(&own.id, &video_device).await.unwrap();
    set_access("viozi", false, None).await;
    assert_denied(video.grant(&own.id, &video_device).await);
    assert_denied(legacy.grant(&own.id, &legacy_device).await);
    local.grant(&shared.id, &local_device).await.unwrap();

    own.node.shutdown().await;
    shared.node.shutdown().await;
    world.server.shutdown().await;
}
