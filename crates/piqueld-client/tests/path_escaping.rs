//! The path builders escape parameters as `@piqueld/client` does, and refuse
//! the same ones: both read the same vectors.

use piqueld_client::paths;
use serde::Deserialize;

/// `packages/piqueld-client/test/path-escaping.json`, which the TypeScript
/// tests read too.
#[derive(Deserialize)]
struct Vectors {
    /// Path parameters and the path segments they must become.
    encoded: Vec<Encoded>,
    /// Path parameters both clients must reject.
    rejected: Vec<String>,
}

/// A path parameter and the path segment it must become.
#[derive(Deserialize)]
struct Encoded {
    segment: String,
    encoded: String,
}

#[test]
fn path_parameters_escape_as_the_typescript_client_does() {
    let vectors: Vectors = serde_json::from_str(include_str!(
        "../../../packages/piqueld-client/test/path-escaping.json"
    ))
    .expect("the vectors parse");
    for Encoded { segment, encoded } in vectors.encoded {
        assert_eq!(
            paths::get_environment(&segment).as_deref(),
            Ok(format!("/api/v1/environments/{encoded}").as_str()),
            "{segment:?}"
        );
    }
    for segment in vectors.rejected {
        assert!(paths::get_environment(&segment).is_err(), "{segment:?}");
    }
}
