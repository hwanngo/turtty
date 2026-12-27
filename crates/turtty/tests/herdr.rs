//! Checks the herdr backend against a stand-in that mimics herdr 0.9.5's command line.

use std::os::unix::fs::PermissionsExt;

use protocol::Role;
use turtty::backend::{BackendError, Backends, Herdr, Preset, PresetKind, Tmux};

const STAND_IN: &str = r#"#!/bin/sh
state="$(dirname "$0")/running"; mkdir -p "$state"
[ -z "$HERDR_ENV" ] || { echo nested >&2; exit 1; }
case "$1 $2 $3" in
"session list --json")
  printf '{"sessions":[{"name":"default","default":true,"running":false,"socket_path":"/x","session_dir":"/x"}'
  printf ',{"name":"old","default":false,"running":false,"socket_path":"/x","session_dir":"/x"}'
  for f in "$state"/*; do [ -e "$f" ] && printf ',{"name":"%s","default":false,"running":true,"socket_path":"/x","session_dir":"/x"}' "$(basename "$f")"; done
  echo ']}' ;;
"session attach "*) [ -t 0 ] || exit 1; touch "$state/$3"; exec sleep 30 ;;
"session stop "*) rm "$state/$3" ;;
*) exit 2 ;;
esac
"#;

#[tokio::test]
async fn herdr_sessions_are_created_listed_attached_and_stopped() {
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("herdr");
    std::fs::write(&program, STAND_IN).unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
    let backends = Backends {
        tmux: Tmux { server_args: vec!["-L".into(), "tbtest-no-such-server".into()], ..Tmux::default() },
        herdr: Some(Herdr { program: program.clone().into(), launcher: vec!["env".into()] }),
        presets: vec![Preset { name: "herdr".into(), kind: PresetKind::Herdr }],
    };
    assert!(backends.list().await.unwrap().is_empty(), "stopped sessions are not offered");

    let session = backends.create("herdr", "agents").await.unwrap();
    assert_eq!((session.id.as_str(), session.backend.as_str()), ("herdr:agents", "herdr"));
    assert!(matches!(backends.create("herdr", "agents").await, Err(BackendError::AlreadyExists)));
    assert_eq!(backends.list().await.unwrap(), std::slice::from_ref(&session));

    let plan = backends.plan_attach(&session.id, Role::Operator).await.unwrap();
    assert_eq!(plan.command.program, program.into_os_string());
    assert_eq!(plan.command.args, ["session", "attach", "agents"]);
    // Attaching to an ended session would silently start a new one.
    assert!(matches!(backends.plan_attach("herdr:old", Role::Operator).await, Err(BackendError::NotFound)));

    backends.close(&session.id).await.unwrap();
    assert!(!backends.exists(&session.id).await.unwrap());
    assert!(matches!(backends.close(&session.id).await, Err(BackendError::NotFound)));
}
