//! herdr-core 的錯誤型別。跟連線（[`super::client`]，只有 Unix 有）分開放：找 `hc` 的 [`super::locate`] 每個平台都編譯。

/// herdr-core 回的錯誤（JSON-RPC error：`kind` 與 `hint` 保留下來），或連線層的問題（`kind` = `unavailable`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
    pub kind: String,
    pub hint: String,
}

impl RpcError {
    pub fn unavailable(message: impl Into<String>) -> Self {
        RpcError {
            code: -32000,
            message: message.into(),
            kind: "unavailable".into(),
            hint: String::new(),
        }
    }

    /// JSON-RPC 的 `error` 物件（只有連得上 core 的平台會用到）。
    #[cfg(unix)]
    pub(super) fn from_json(v: &serde_json::Value) -> Self {
        RpcError {
            code: v
                .get("code")
                .and_then(serde_json::Value::as_i64)
                .unwrap_or(-32000),
            message: v
                .get("message")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("herdr-core 回了錯誤但沒有說明")
                .to_string(),
            kind: v
                .pointer("/data/kind")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .to_string(),
            hint: v
                .pointer("/data/hint")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .to_string(),
        }
    }
}

impl std::fmt::Display for RpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)?;
        match (self.kind.is_empty(), self.hint.is_empty()) {
            (true, true) => Ok(()),
            (false, true) => write!(f, "（{}）", self.kind),
            (true, false) => write!(f, "（{}）", self.hint),
            (false, false) => write!(f, "（{}：{}）", self.kind, self.hint),
        }
    }
}

impl std::error::Error for RpcError {}

impl From<RpcError> for crate::Error {
    fn from(e: RpcError) -> Self {
        crate::Error::External(format!("herdr-core：{e}"))
    }
}
