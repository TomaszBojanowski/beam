// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

/// Longer texts are sent as files, as in the official app.
pub const MAX_TEXT_LEN: usize = 16 * 1024;

/// How a device describes itself to others. Also the body of `POST /register`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInfo {
    pub alias: String,
    pub version: String,
    pub device_model: Option<String>,
    pub device_type: Option<DeviceType>,
    pub fingerprint: String,
    pub port: u16,
    pub protocol: Scheme,
    #[serde(default)]
    pub download: bool,
}

/// Response to `POST /register` and `GET /info`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InfoResponse {
    pub alias: String,
    pub version: String,
    pub device_model: Option<String>,
    pub device_type: Option<DeviceType>,
    pub fingerprint: String,
    #[serde(default)]
    pub download: bool,
}

impl InfoResponse {
    /// The device that has answered on `port`.
    pub fn at_port(self, port: u16) -> DeviceInfo {
        DeviceInfo {
            alias: self.alias,
            version: self.version,
            device_model: self.device_model,
            device_type: self.device_type,
            fingerprint: self.fingerprint,
            port,
            protocol: Scheme::Https,
            download: self.download,
        }
    }
}

impl From<&DeviceInfo> for InfoResponse {
    fn from(info: &DeviceInfo) -> Self {
        Self {
            alias: info.alias.clone(),
            version: info.version.clone(),
            device_model: info.device_model.clone(),
            device_type: info.device_type,
            fingerprint: info.fingerprint.clone(),
            download: info.download,
        }
    }
}

/// UDP multicast message: an announcement, or a response to one if `announce` is false.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Announcement {
    #[serde(flatten)]
    pub info: DeviceInfo,
    #[serde(default)]
    pub announce: bool,
}

/// Body of `POST /prepare-upload`.
#[derive(Debug, Serialize, Deserialize)]
pub struct PrepareUploadRequest {
    pub info: DeviceInfo,
    /// By file ID.
    pub files: HashMap<String, FileInfo>,
}

impl PrepareUploadRequest {
    /// The text, if this is a text and not files. The spec does not define it, so this follows
    /// the official app: a single text file with the whole content in `preview`.
    pub fn text(&self) -> Option<&str> {
        let mut files = self.files.values();
        let (Some(file), None) = (files.next(), files.next()) else {
            return None;
        };
        file.preview
            .as_deref()
            .filter(|text| file.file_type.starts_with("text/") && text.len() <= MAX_TEXT_LEN)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileInfo {
    pub id: String,
    pub file_name: String,
    /// In bytes.
    pub size: u64,
    pub file_type: String,
    pub sha256: Option<String>,
    pub preview: Option<String>,
    /// Since protocol 2.1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<FileMetadata>,
}

/// When the file was changed and read last, in ISO 8601, like "2021-01-01T12:34:56.789Z". Either
/// can be missing.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FileMetadata {
    pub modified: Option<String>,
    pub accessed: Option<String>,
}

/// Response to `POST /prepare-upload`.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrepareUploadResponse {
    pub session_id: String,
    /// Tokens by file ID.
    pub files: HashMap<String, String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeviceType {
    Mobile,
    Web,
    Headless,
    Server,
    /// Also the fallback for unknown values, like in the official implementation.
    #[serde(other)]
    Desktop,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scheme {
    Http,
    Https,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn announcement_matches_spec() {
        let message = json!({
            "alias": "Nice Orange",
            "version": "2.0",
            "deviceModel": "Samsung",
            "deviceType": "mobile",
            "fingerprint": "random string",
            "port": 53317,
            "protocol": "https",
            "download": true,
            "announce": true
        });

        let parsed: Announcement = serde_json::from_value(message.clone()).unwrap();

        assert_eq!(parsed.info.device_type, Some(DeviceType::Mobile));
        assert_eq!(serde_json::to_value(parsed).unwrap(), message);
    }

    #[test]
    fn info_response_matches_spec() {
        let info = DeviceInfo {
            alias: "Nice Orange".into(),
            version: "2.0".into(),
            device_model: Some("Samsung".into()),
            device_type: Some(DeviceType::Mobile),
            fingerprint: "random string".into(),
            port: 53317,
            protocol: Scheme::Https,
            download: true,
        };

        assert_eq!(
            serde_json::to_value(InfoResponse::from(&info)).unwrap(),
            json!({
                "alias": "Nice Orange",
                "version": "2.0",
                "deviceModel": "Samsung",
                "deviceType": "mobile",
                "fingerprint": "random string",
                "download": true
            })
        );
    }

    #[test]
    fn prepare_upload_text_and_files() {
        let request = |files: serde_json::Value| -> PrepareUploadRequest {
            serde_json::from_value(json!({
                "info": {
                    "alias": "Nice Orange",
                    "version": "2.0",
                    "deviceModel": "Samsung",
                    "deviceType": "mobile",
                    "fingerprint": "random string",
                    "port": 53317,
                    "protocol": "https",
                    "download": true
                },
                "files": files
            }))
            .unwrap()
        };
        let image = json!({
            "id": "some file id",
            "fileName": "my image.png",
            "size": 324242,
            "fileType": "image/jpeg",
            "sha256": "*sha256 hash*",
            "preview": "*preview data*",
            "metadata": { "modified": "2021-01-01T12:34:56Z", "accessed": null }
        });
        let text = |preview: Option<String>| {
            json!({
                "id": "t",
                "fileName": "a.txt",
                "size": 5,
                "fileType": "text/plain",
                "preview": preview
            })
        };
        let hello = || text(Some("hello".into()));

        assert_eq!(request(json!({ "t": hello() })).text(), Some("hello"));
        assert_eq!(request(json!({ "t": text(None) })).text(), None);
        let long = text(Some("a".repeat(MAX_TEXT_LEN + 1)));
        assert_eq!(request(json!({ "t": long })).text(), None);
        assert_eq!(request(json!({ "i": image })).text(), None);
        assert_eq!(request(json!({ "t": hello(), "i": image })).text(), None);

        let files = request(json!({ "i": image })).files;
        let metadata = files["i"].metadata.as_ref().unwrap();
        assert_eq!(metadata.modified.as_deref(), Some("2021-01-01T12:34:56Z"));
        assert_eq!(metadata.accessed, None);
        assert_eq!(request(json!({ "t": hello() })).files["t"].metadata, None);
    }

    #[test]
    fn nullable_optional_and_unknown_values() {
        let mut message = json!({
            "alias": "Secret Banana",
            "version": "2.0",
            "deviceModel": null,
            "deviceType": null,
            "fingerprint": "random string",
            "port": 53317,
            "protocol": "http",
            "announce": false
        });

        let parsed: Announcement = serde_json::from_value(message.clone()).unwrap();
        assert_eq!(parsed.info.device_model, None);
        assert_eq!(parsed.info.device_type, None);
        assert!(!parsed.info.download);

        message["deviceType"] = json!("toaster");
        let parsed: Announcement = serde_json::from_value(message).unwrap();
        assert_eq!(parsed.info.device_type, Some(DeviceType::Desktop));
    }
}
