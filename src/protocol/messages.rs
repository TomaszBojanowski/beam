use serde::{Deserialize, Serialize};

/// How a device describes itself to others.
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

/// UDP multicast message: an announcement, or a response to one if `announce` is false.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Announcement {
    #[serde(flatten)]
    pub info: DeviceInfo,
    #[serde(default)]
    pub announce: bool,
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
