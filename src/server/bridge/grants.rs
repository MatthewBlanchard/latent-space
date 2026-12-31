// Local session capabilities. Never forward management or tool keys upstream.
use super::*;
use axum::{Json, extract::Path};
use std::collections::BTreeSet;

#[derive(Clone, Deserialize, serde::Serialize)]
#[serde(tag = "mode", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Scope {
    Observe,
    Selected { pilots: BTreeSet<usize> },
    Org,
}

impl Scope {
    pub(super) fn check(&self, request: &Value) -> std::result::Result<(), &'static str> {
        if matches!(self, Self::Org) {
            return Ok(());
        }
        if request.as_object().is_some_and(|obj| obj.len() == 1) {
            if request["inspect"].is_u64() {
                return Ok(());
            }
            if let Self::Selected { pilots } = self {
                let allowed = |v: &Value| {
                    v["pilot"]
                        .as_u64()
                        .and_then(|n| usize::try_from(n).ok())
                        .is_some_and(|n| pilots.contains(&n))
                };
                if allowed(&request["edit"])
                    || request["batches"]
                        .as_array()
                        .is_some_and(|a| !a.is_empty() && a.iter().all(allowed))
                {
                    return Ok(());
                }
            }
        }
        Err(if matches!(self, Self::Observe) {
            "read_only"
        } else {
            "pilot_not_granted"
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Spec {
    name: String,
    scope: Scope,
}

struct Grant {
    name: String,
    scope: Scope,
    token: String,
    expires: watch::Sender<()>,
}

#[derive(Default)]
pub(super) struct Grants {
    // Keep revoked descriptors empty and reserved until shutdown. Reusing a
    // descriptor would let a saved /proc path point at a different tool's key.
    files: Vec<(File, Option<Grant>)>,
}

fn path(file: &File) -> String {
    format!("/proc/{}/fd/{}", std::process::id(), file.as_raw_fd())
}

impl Grants {
    pub(super) fn authorize(&self, token: &str) -> Option<(Scope, watch::Receiver<()>)> {
        self.files
            .iter()
            .filter_map(|(_, g)| g.as_ref())
            .find(|g| g.token == token)
            .map(|g| (g.scope.clone(), g.expires.subscribe()))
    }
    fn listing(&self) -> Json<Value> {
        Json(Value::Array(
            self.files
                .iter()
                .enumerate()
                .filter_map(|(id, (file, grant))| {
                    let grant = grant.as_ref()?;
                    Some(json!({"id":id,"path":path(file),"name":grant.name,"scope":grant.scope}))
                })
                .collect(),
        ))
    }
    fn add(&mut self, url: &str, spec: Spec) -> Result<()> {
        let token = key()?;
        let file = tempfile::tempfile()?;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        serde_json::to_writer(&file, &json!({"url":url,"token":token,"scope":spec.scope}))?;
        self.files.push((
            file,
            Some(Grant {
                name: spec.name,
                scope: spec.scope,
                token,
                expires: watch::channel(()).0,
            }),
        ));
        Ok(())
    }
}

fn manager(headers: &HeaderMap, access: &Access) -> std::result::Result<(), StatusCode> {
    if headers
        .get("authorization")
        .and_then(|h| h.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        == Some(&access.manager)
    {
        Ok(())
    } else {
        Err(StatusCode::FORBIDDEN)
    }
}

pub(super) async fn list(
    State(access): State<Arc<Access>>,
    headers: HeaderMap,
) -> Result<Json<Value>, StatusCode> {
    manager(&headers, &access)?;
    Ok(access.grants.lock().unwrap().listing())
}

pub(super) async fn create(
    State(access): State<Arc<Access>>,
    headers: HeaderMap,
    Json(mut spec): Json<Spec>,
) -> Result<Json<Value>, StatusCode> {
    manager(&headers, &access)?;
    spec.name = spec.name.trim().to_owned();
    if spec.name.is_empty()
        || spec.name.len() > 80
        || spec.name.chars().any(char::is_control)
        || matches!(&spec.scope,Scope::Selected{pilots} if pilots.is_empty() || pilots.len()>10000)
    {
        return Err(StatusCode::BAD_REQUEST);
    }
    let mut grants = access.grants.lock().unwrap();
    if grants.files.len() >= 256 {
        return Err(StatusCode::TOO_MANY_REQUESTS);
    }
    grants
        .add(&access.url, spec)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(grants.listing())
}

pub(super) async fn revoke(
    State(access): State<Arc<Access>>,
    headers: HeaderMap,
    Path(id): Path<usize>,
) -> Result<Json<Value>, StatusCode> {
    manager(&headers, &access)?;
    let mut grants = access.grants.lock().unwrap();
    let (file, grant) = grants.files.get_mut(id).ok_or(StatusCode::NOT_FOUND)?;
    // Drop the sole sender before replying. All live receivers and commands
    // still waiting in the local channel observe revocation immediately.
    grant.take();
    file.set_len(0)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(grants.listing())
}
