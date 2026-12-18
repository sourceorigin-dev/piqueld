//! The path builders escape parameters as `@piqueld/client` does: both read
//! the same vectors.

use piqueld_client::paths;
use serde::Deserialize;

/// A path parameter and the path segment it must become.
#[derive(Deserialize)]
struct Vector {
    segment: String,
    encoded: String,
}

#[test]
fn path_parameters_escape_as_the_typescript_client_does() {
    let vectors: Vec<Vector> = serde_json::from_str(include_str!(
        "../../../packages/piqueld-client/test/path-escaping.json"
    ))
    .expect("the vectors parse");
    for Vector { segment, encoded } in vectors {
        assert_eq!(
            paths::get_environment(&segment),
            format!("/api/v1/environments/{encoded}"),
            "{segment:?}"
        );
    }
}
