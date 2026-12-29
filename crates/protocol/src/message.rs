use serde::{Deserialize, Serialize};

/// What a person may do on a machine. Ordered: `Viewer < Operator`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// May watch output only.
    Viewer,
    /// May type, resize, create and close sessions. Equivalent to shell access.
    Operator,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TermSize {
    pub cols: u16,
    pub rows: u16,
}

impl TermSize {
    /// Keeps absurd or hostile sizes away from the PTY.
    pub fn clamped(self) -> Self {
        Self { cols: self.cols.clamp(2, 1000), rows: self.rows.clamp(2, 1000) }
    }
}

/// Where a browser wants to continue from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Resume {
    pub epoch: String,
    pub offset: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInfo {
    /// Opaque and stable for the life of the session, for example `tmux:$3@1700000000`.
    pub id: String,
    pub name: String,
    pub backend: String,
    /// Unix seconds, when the backend reports it.
    pub created_at: Option<u64>,
    /// Clients attached by any means, including local terminals.
    pub attached: u32,
    /// Whether a window rang the bell since somebody last looked at it.
    #[serde(default)]
    pub bell: bool,
    /// The program in the foreground of the current pane.
    #[serde(default)]
    pub command: Option<String>,
    /// Unix seconds of the last output in the current window.
    #[serde(default)]
    pub active_at: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PresetInfo {
    pub name: String,
    pub backend: String,
}

/// What a service offers beyond version 0.1: windows, history and new names for tmux sessions, and
/// uploads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Features {
    /// Largest file it takes, in bytes. Zero if it takes none.
    #[serde(default)]
    pub max_upload: u64,
}

/// A window of a tmux session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowInfo {
    /// Stable while the window exists, for example `@7`.
    pub id: String,
    /// The number people see.
    pub index: u32,
    pub name: String,
    pub active: bool,
    pub bell: bool,
}

/// Browser to service, relayed by the hub.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BrowserMessage {
    ListSessions {
        request_id: u32,
    },
    CreateSession {
        request_id: u32,
        preset: String,
        name: String,
    },
    CloseSession {
        request_id: u32,
        session: String,
    },
    RenameSession {
        request_id: u32,
        session: String,
        name: String,
    },
    ListWindows {
        request_id: u32,
        session: String,
    },
    /// Changes the window for everyone in the session.
    SelectWindow {
        request_id: u32,
        session: String,
        /// A [`WindowInfo::id`], `next` or `previous`.
        window: String,
    },
    /// Reads the text of the current pane from its end. The first request, without `before`, takes
    /// a copy that later ones continue, each with the `before` it was told.
    ReadHistory {
        request_id: u32,
        session: String,
        #[serde(default)]
        before: Option<u64>,
    },
    /// Announces a file, whose bytes follow in [`crate::FrameKind::Upload`] frames once the service
    /// reports progress. A connection sends one at a time; another one replaces it.
    Upload {
        request_id: u32,
        name: String,
        size: u64,
    },
    CancelUpload,
    Attach {
        request_id: u32,
        session: String,
        size: TermSize,
        resume: Option<Resume>,
    },
    /// The connection is gone, and may come back.
    Detach,
    /// The terminal was closed for good. Services older than this message ignore it.
    Leave,
    Resize {
        size: TermSize,
    },
    Ack {
        offset: u64,
    },
    /// Whether anybody can see this terminal. If not, its output arrives rarely and in small parts.
    /// Every attach starts out visible.
    SetVisible {
        visible: bool,
    },
}

impl BrowserMessage {
    /// The least privileged role allowed to send this message.
    pub fn required_role(&self) -> Role {
        match self {
            // History too, because it holds what happened before somebody was let in to watch.
            Self::CreateSession { .. }
            | Self::CloseSession { .. }
            | Self::RenameSession { .. }
            | Self::SelectWindow { .. }
            | Self::ReadHistory { .. }
            | Self::Upload { .. }
            | Self::CancelUpload
            | Self::Resize { .. } => Role::Operator,
            Self::ListSessions { .. }
            | Self::ListWindows { .. }
            | Self::Attach { .. }
            | Self::Detach
            | Self::Leave
            | Self::Ack { .. }
            | Self::SetVisible { .. } => Role::Viewer,
        }
    }

    pub fn request_id(&self) -> Option<u32> {
        match self {
            Self::ListSessions { request_id }
            | Self::CreateSession { request_id, .. }
            | Self::CloseSession { request_id, .. }
            | Self::RenameSession { request_id, .. }
            | Self::ListWindows { request_id, .. }
            | Self::SelectWindow { request_id, .. }
            | Self::ReadHistory { request_id, .. }
            | Self::Upload { request_id, .. }
            | Self::Attach { request_id, .. } => Some(*request_id),
            Self::CancelUpload
            | Self::Detach
            | Self::Leave
            | Self::Resize { .. }
            | Self::Ack { .. }
            | Self::SetVisible { .. } => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    Forbidden,
    NotFound,
    AlreadyExists,
    Invalid,
    MachineOffline,
    InputOverflow,
    Backend,
}

/// Service or hub to browser.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServiceMessage {
    Sessions {
        request_id: u32,
        sessions: Vec<SessionInfo>,
        presets: Vec<PresetInfo>,
        /// Missing from services older than 0.2.
        #[serde(default)]
        features: Option<Features>,
    },
    Created {
        request_id: u32,
        session: SessionInfo,
    },
    Closed {
        request_id: u32,
    },
    Renamed {
        request_id: u32,
    },
    /// Also answers [`BrowserMessage::SelectWindow`].
    Windows {
        request_id: u32,
        windows: Vec<WindowInfo>,
    },
    History {
        request_id: u32,
        text: String,
        /// Where earlier text ends, or `None` if there is none.
        before: Option<u64>,
    },
    /// The service has stored this many bytes. The browser may send [`crate::UPLOAD_WINDOW`] more.
    UploadProgress {
        request_id: u32,
        received: u64,
    },
    Uploaded {
        request_id: u32,
        path: String,
    },
    /// Output continues at `offset`. If `reset`, the browser must clear its terminal first.
    /// Output below `live_from` is a replay, during which automatic terminal replies stay muted.
    Attached {
        request_id: u32,
        epoch: String,
        offset: u64,
        live_from: u64,
        reset: bool,
        size: TermSize,
    },
    /// The terminal has a new size that this browser did not choose.
    Resized {
        size: TermSize,
    },
    /// The service had to restart this attachment; the browser should attach again.
    Detached,
    SessionEnded,
    /// Sent by the hub.
    MachineStatus {
        online: bool,
        role: Role,
    },
    Error {
        request_id: Option<u32>,
        code: ErrorCode,
        message: String,
    },
}

/// Hub to service.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum HubMessage {
    Challenge {
        nonce: String,
    },
    Welcome {
        version: u16,
    },
    Refused {
        reason: String,
    },
    Request {
        channel: u32,
        role: Role,
        /// Opaque user ID. A retained attachment can only be resumed by the same principal.
        principal: String,
        body: BrowserMessage,
    },
}

/// Service to hub.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MachineMessage {
    Authenticate {
        machine_id: String,
        nonce: String,
        /// Base64url (no padding) Ed25519 signature over [`crate::AuthContext::signing_bytes`].
        signature: String,
        min_version: u16,
        max_version: u16,
        service_version: String,
    },
    Event {
        channel: u32,
        body: ServiceMessage,
    },
    Bell(Bell),
}

/// A session rang. Meant for people who are not looking at it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bell {
    /// As in [`SessionInfo::id`].
    pub session: String,
    pub name: String,
    /// The principals who have it on their screen.
    pub seen_by: Vec<String>,
    /// What `turtty notify` was told to say. Older hubs ignore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_shape_is_stable() {
        let attach = BrowserMessage::Attach {
            request_id: 1,
            session: "tmux:$3".into(),
            size: TermSize { cols: 80, rows: 24 },
            resume: None,
        };
        assert_eq!(
            serde_json::to_string(&attach).unwrap(),
            r#"{"type":"attach","request_id":1,"session":"tmux:$3","size":{"cols":80,"rows":24},"resume":null}"#
        );
        // Fields a client omits or a newer peer adds must not break parsing.
        let parsed: BrowserMessage =
            serde_json::from_str(r#"{"type":"ack","offset":9,"future":true}"#).unwrap();
        assert_eq!(parsed, BrowserMessage::Ack { offset: 9 });
        assert_eq!(
            serde_json::to_string(&BrowserMessage::SetVisible { visible: false }).unwrap(),
            r#"{"type":"set_visible","visible":false}"#
        );
        let bell =
            Bell { session: "tmux:$3@1".into(), name: "a".into(), seen_by: vec!["u".into()], text: None };
        let json = r#"{"type":"bell","session":"tmux:$3@1","name":"a","seen_by":["u"]}"#;
        assert_eq!(serde_json::to_string(&MachineMessage::Bell(bell.clone())).unwrap(), json);
        assert_eq!(serde_json::from_str::<MachineMessage>(json).unwrap(), MachineMessage::Bell(bell));
        let upload = BrowserMessage::Upload { request_id: 2, name: "a.png".into(), size: 3 };
        assert_eq!(
            serde_json::to_string(&upload).unwrap(),
            r#"{"type":"upload","request_id":2,"name":"a.png","size":3}"#
        );
        // From a service of version 0.1.
        let sessions = r#"{"type":"sessions","request_id":1,"sessions":[],"presets":[]}"#;
        let ServiceMessage::Sessions { features, .. } = serde_json::from_str(sessions).unwrap() else {
            panic!()
        };
        assert_eq!(features, None);
        // From a service that does not report these yet.
        let session = r#"{"id":"a","name":"b","backend":"tmux","created_at":null,"attached":0}"#;
        let session: SessionInfo = serde_json::from_str(session).unwrap();
        assert_eq!((session.bell, session.command, session.active_at), (false, None, None));
    }

    #[test]
    fn only_watching_is_open_to_viewers() {
        assert!(Role::Viewer < Role::Operator);
        let size = TermSize { cols: 80, rows: 24 };
        assert_eq!(BrowserMessage::Resize { size }.required_role(), Role::Operator);
        assert_eq!(BrowserMessage::Ack { offset: 0 }.required_role(), Role::Viewer);
        let history = BrowserMessage::ReadHistory { request_id: 1, session: "a".into(), before: None };
        assert_eq!(history.required_role(), Role::Operator);
        let upload = BrowserMessage::Upload { request_id: 1, name: "a".into(), size: 1 };
        assert_eq!(upload.required_role(), Role::Operator);
    }
}
