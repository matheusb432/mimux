use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, utoipa::ToSchema)]
pub struct ApiErrorBody {
    pub error: String,
    /// File path associated with the failure, when the operation addresses one path.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::ApiErrorBody;

    #[test]
    fn round_trips_with_a_file_path() {
        let error = ApiErrorBody {
            error: "not a directory".into(),
            path: Some("/etc/hosts".into()),
        };

        let json = serde_json::to_string(&error).unwrap();
        assert_eq!(json, r#"{"error":"not a directory","path":"/etc/hosts"}"#);
        let round_trip: ApiErrorBody = serde_json::from_str(&json).unwrap();
        assert_eq!(round_trip, error);
    }

    #[test]
    fn omits_an_absent_file_path() {
        let error = ApiErrorBody {
            error: "internal server error".into(),
            path: None,
        };

        assert_eq!(
            serde_json::to_string(&error).unwrap(),
            r#"{"error":"internal server error"}"#,
        );
    }
}
