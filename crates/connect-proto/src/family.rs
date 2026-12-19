//! Node access and website delegation. Neither kind of invitation is a login credential.
use serde::{Deserialize, Serialize};

use crate::EndpointKey;
use crate::api::ShareView;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InviteKind {
    App,
    Member,
    Web,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InviteRequest {
    pub kind: InviteKind,
    pub node_id: Option<String>,
    #[serde(default)]
    pub services: Vec<String>,
    pub access_until: Option<u64>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InviteCode {
    pub id: String,
    pub code: String,
    pub expires_at: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ClaimRequest {
    pub code: String,
    pub device_id: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Approval {
    pub certificate: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Claim {
    pub id: String,
}

/// The requesting device can match an approval to its original invitation
/// even if it already had a share on this node. Missing entries have ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceClaim {
    pub id: String,
    pub share_id: Option<String>,
}

/// The local administrator sees only claimed requests for this node.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeInvitation {
    pub id: String,
    pub device_key: EndpointKey,
    pub device_name: String,
    pub claimant: String,
    pub app: Option<String>,
    pub services: Vec<String>,
    pub expires_at: u64,
    pub access_until: Option<u64>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingInvite {
    pub id: String,
    pub kind: InviteKind,
    pub node_id: Option<String>,
    pub services: Vec<String>,
    pub expires_at: u64,
    pub access_until: Option<u64>,
    pub claimant: Option<String>,
    pub device_key: Option<EndpointKey>,
    pub device_name: Option<String>,
    pub app: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Family {
    pub invites: Vec<PendingInvite>,
    #[serde(default)]
    pub claims: Vec<DeviceClaim>,
    pub shares: Vec<ShareView>,
    pub received: Vec<ShareView>,
    pub web_linked: bool,
    pub certificates: Vec<String>,
}
