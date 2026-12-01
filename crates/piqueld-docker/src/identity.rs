//! The labels and names that mark a Docker resource as piqueld's, and the filters
//! and checks that find and verify them.
use super::{
    APPLICATION_LABEL, BTreeMap, BollardDocker, BollardResult, CreateImageOptionsBuilder, Docker,
    DockerError, EnvironmentId, HashMap, INSTANCE_LABEL, ImageSource, MANAGED_LABEL, RegistryLogin,
    ResourceKind, SERVICE_LABEL, TryStreamExt, docker_resource_name,
    docker_resource_readable_prefix,
};
use piqueld_core::resource::LINK_LABEL;

/// Label Swarm puts on every task container, naming its service's ID.
pub(super) const SWARM_SERVICE_ID_LABEL: &str = "com.docker.swarm.service.id";
/// Label Swarm puts on every task container, naming its service.
pub(super) const SWARM_SERVICE_NAME_LABEL: &str = "com.docker.swarm.service.name";
/// Label Swarm puts on every task container, naming its task's ID.
pub(super) const SWARM_TASK_ID_LABEL: &str = "com.docker.swarm.task.id";

/// Docker list filters, such as `{"label": ["<key>=<value>"]}`.
pub(super) type Filters = HashMap<String, Vec<String>>;

impl BollardDocker {
    /// The filter selecting resources that carry every one of `labels`, each
    /// a `key` or `key=value`.
    pub(super) fn label_filter(labels: Vec<String>) -> Filters {
        HashMap::from([("label".to_owned(), labels)])
    }

    /// Builds the Docker label filter selecting one application's resources.
    ///
    /// ```text
    /// app-notes → {"label": ["<APPLICATION_LABEL>=app-notes"]}
    /// ```
    pub(super) fn application_label_filter(application: &EnvironmentId) -> Filters {
        Self::label_filter(vec![format!("{APPLICATION_LABEL}={application}")])
    }

    /// Selects every resource piqueld manages, whatever its instance or
    /// environment.
    pub(super) fn managed_filter() -> Filters {
        Self::label_filter(vec![format!("{MANAGED_LABEL}=true")])
    }

    /// Selects the link networks importers own for their links to `exporter`.
    pub(super) fn link_label_filter(exporter: &EnvironmentId) -> Filters {
        Self::label_filter(vec![format!("{LINK_LABEL}={exporter}")])
    }

    /// Whether `labels` mark a network another environment owns for its link
    /// to `exporter`. Its owner and name are checked before any use.
    pub(super) fn linked(labels: &BTreeMap<String, String>, exporter: &EnvironmentId) -> bool {
        labels.get(LINK_LABEL).map(String::as_str) == Some(exporter.as_str())
            && labels.get(APPLICATION_LABEL).map(String::as_str) != Some(exporter.as_str())
    }

    /// Builds the complementary name filter used to detect canonical resources
    /// whose ownership labels are missing or belong to another application.
    pub(super) fn application_name_filter(application: &EnvironmentId) -> Filters {
        HashMap::from([(
            "name".to_owned(),
            vec![docker_resource_readable_prefix(application)],
        )])
    }

    /// Returns whether a Docker resource can belong to this application.
    ///
    /// Resource names are truncated for Docker, so ownership labels remain the
    /// authoritative fallback when the readable name prefix is ambiguous.
    ///
    /// 1. Labelled for `app`: relevant.
    /// 2. Labelled for another valid application and named canonically for
    ///    that owner (but not for `app`): not relevant.
    /// 3. Otherwise: relevant when the name carries `app`'s readable prefix,
    ///    so unlabelled look-alikes surface as conflicts instead of vanishing.
    pub(super) fn relevant(
        name: &str,
        labels: &BTreeMap<String, String>,
        app: &EnvironmentId,
    ) -> bool {
        if let Some(owner) = labels.get(APPLICATION_LABEL) {
            if owner == app.as_str() {
                return true;
            }
            if let Ok(owner) = EnvironmentId::parse(owner.clone()) {
                if piqueld_core::DockerNetworkName::parse(name).is_ok_and(|name| {
                    name.is_canonical(&owner, labels) && !name.is_canonical(app, labels)
                }) {
                    return false;
                }
                let kind = if labels.contains_key(SERVICE_LABEL) {
                    ResourceKind::Service
                } else {
                    ResourceKind::Network
                };
                let logical_name = labels.get(SERVICE_LABEL).map(String::as_str);
                if name == docker_resource_name(&owner, kind, logical_name)
                    && name != docker_resource_name(app, kind, logical_name)
                {
                    return false;
                }
            }
        }
        name.starts_with(&docker_resource_readable_prefix(app))
    }

    /// Checks the immutable overlay-network settings supported by piqueld.
    ///
    /// Docker may add its VXLAN identifier to `options` after creation; that
    /// backend-assigned value is the only tolerated option.
    pub(super) fn network_configuration_matches(network: &bollard::models::Network) -> bool {
        network.driver.as_deref() == Some("overlay")
            && !network.internal.unwrap_or(false)
            && network.attachable.unwrap_or(false)
            && !network.enable_ipv6.unwrap_or(false)
            && !network.config_only.unwrap_or(false)
            && network
                .config_from
                .as_ref()
                .is_none_or(|config| config.network.as_deref().is_none_or(str::is_empty))
            && !network.ingress.unwrap_or(false)
            && network.options.as_ref().is_none_or(|options| {
                options
                    .keys()
                    .all(|key| key == "com.docker.network.driver.overlay.vxlanid_list")
            })
    }

    /// Checks the local, option-free volume settings supported by piqueld.
    pub(super) fn volume_configuration_matches(volume: &bollard::models::Volume) -> bool {
        volume.driver == "local"
            && volume.options.is_empty()
            && volume.cluster_volume.is_none()
            && volume.scope.is_none_or(|scope| {
                matches!(
                    scope,
                    bollard::models::VolumeScopeEnum::EMPTY
                        | bollard::models::VolumeScopeEnum::LOCAL
                )
            })
    }

    /// Rechecks ownership labels, resource role, and the canonical name before
    /// mutating an existing Docker resource. `observed` takes Docker's label map as-is.
    ///
    /// # Errors
    /// Returns [`DockerError::OwnershipConflict`] unless `expected` owns it.
    pub(super) fn check_ownership(
        observed: HashMap<String, String>,
        expected: &BTreeMap<String, String>,
        kind: ResourceKind,
        name: &str,
    ) -> Result<(), DockerError> {
        let observed = observed.into_iter().collect::<BTreeMap<_, _>>();
        let application = expected
            .get(APPLICATION_LABEL)
            .and_then(|value| EnvironmentId::parse(value.clone()).ok());
        let instance = expected
            .get(INSTANCE_LABEL)
            .and_then(|value| piqueld_core::InstanceId::parse(value.clone()).ok());
        let owned = application
            .zip(instance)
            .is_some_and(|(application, instance)| {
                expected.get(MANAGED_LABEL).map(String::as_str) == Some("true")
                    && expected
                        .get(SERVICE_LABEL)
                        .is_none_or(|service| observed.get(SERVICE_LABEL) == Some(service))
                    && piqueld_core::OwnershipState::for_resource(
                        &observed,
                        &instance,
                        &application,
                        kind,
                        name,
                    ) == piqueld_core::OwnershipState::Owned
            });
        if owned {
            Ok(())
        } else {
            Err(DockerError::OwnershipConflict)
        }
    }

    /// Accepts an existing resource named like a desired one only when it is
    /// owned (see [`Self::check_ownership`]) and its immutable settings match,
    /// else fails with [`DockerError::ConfigurationConflict`].
    pub(super) fn check_existing(
        observed: HashMap<String, String>,
        expected: &BTreeMap<String, String>,
        kind: ResourceKind,
        name: &str,
        configuration_matches: bool,
    ) -> Result<(), DockerError> {
        Self::check_ownership(observed, expected, kind, name)?;
        if configuration_matches {
            Ok(())
        } else {
            Err(DockerError::ConfigurationConflict)
        }
    }

    /// The managed, instance, and application labels of `ownership`, which
    /// select an environment's resources, or a validation error naming
    /// `operation` when one is missing.
    pub(super) fn environment_labels<'a>(
        ownership: &'a BTreeMap<String, String>,
        operation: &'static str,
    ) -> Result<[(&'static str, &'a str); 3], DockerError> {
        let label = |key: &'static str| {
            ownership
                .get(key)
                .map(|value| (key, value.as_str()))
                .ok_or(DockerError::Validation(operation))
        };
        Ok([
            label(MANAGED_LABEL)?,
            label(INSTANCE_LABEL)?,
            label(APPLICATION_LABEL)?,
        ])
    }
}

#[async_trait::async_trait]
impl ImageSource for Docker {
    /// Inspects the local image; a 404 means the reference was never pulled.
    async fn repo_digests(&self, reference: &str) -> Result<Option<Vec<String>>, DockerError> {
        Ok(self
            .inspect_image(reference)
            .await
            .found()
            .map_err(|error| DockerError::image_resolution("inspect image", error))?
            .map(|image| image.repo_digests.unwrap_or_default()))
    }

    /// Pulls through the Engine, sending `login` as `X-Registry-Auth` for
    /// the reference's registry host, draining and discarding the progress
    /// stream.
    async fn pull(
        &self,
        reference: &str,
        login: Option<&RegistryLogin>,
    ) -> Result<(), DockerError> {
        self.create_image(
            Some(
                CreateImageOptionsBuilder::default()
                    .from_image(reference)
                    .build(),
            ),
            None,
            login.map(|login| bollard::auth::DockerCredentials {
                username: Some(login.username.to_string()),
                password: Some(login.password.clone()),
                serveraddress: piqueld_core::ImageReference::parse(reference)
                    .ok()
                    .map(|reference| reference.registry().to_string()),
                ..Default::default()
            }),
        )
        .try_for_each(|_| std::future::ready(Ok(())))
        .await
        .map_err(|error| DockerError::image_resolution("pull image", error))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Pulls with `login` from a fake Engine on a Unix socket, and
    /// returns the `X-Registry-Auth` header the pull sent, decoded.
    async fn registry_auth(login: Option<&RegistryLogin>) -> Option<serde_json::Value> {
        use base64::Engine as _;
        use std::io::{Read as _, Write as _};
        let directory = tempfile::tempdir().expect("the directory is created");
        let socket = directory.path().join("docker.sock");
        let listener = std::os::unix::net::UnixListener::bind(&socket).expect("the socket binds");
        let engine = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("the pull connects");
            let (mut request, mut buffer) = (Vec::new(), [0; 4096]);
            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                let read = stream.read(&mut buffer).expect("the request reads");
                request.extend_from_slice(&buffer[..read]);
            }
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                .expect("the reply is sent");
            String::from_utf8(request).expect("the headers are text")
        });
        let socket = socket.to_str().expect("the path is UTF-8");
        let docker = Docker::connect_with_unix(socket, 5, bollard::API_DEFAULT_VERSION)
            .expect("the client is built");
        ImageSource::pull(&docker, "ghcr.io/example/private:1", login)
            .await
            .expect("the pull succeeds");
        let request = engine.join().expect("the engine answers");
        request.lines().find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("x-registry-auth").then(|| {
                let json = base64::engine::general_purpose::STANDARD
                    .decode(value.trim())
                    .expect("the header is base64");
                serde_json::from_slice(&json).expect("the header is JSON")
            })
        })
    }

    #[tokio::test]
    async fn pulls_send_the_login_as_registry_auth_only_when_given_one() {
        let login = RegistryLogin {
            username: piqueld_core::RegistryUsername::parse("bot").expect("the username is valid"),
            password: "token".into(),
        };
        let auth = registry_auth(Some(&login))
            .await
            .expect("the login is sent");
        assert_eq!(
            (&auth["username"], &auth["password"], &auth["serveraddress"]),
            (&"bot".into(), &"token".into(), &"ghcr.io".into())
        );
        assert_eq!(registry_auth(None).await, None);
    }

    /// Docker reports an unused `ConfigFrom` as null or with an empty
    /// network, and adds its VXLAN option; a named source is a conflict.
    #[test]
    fn empty_config_from_is_an_engine_default_but_named_sources_are_conflicts() {
        let mut network: bollard::models::Network = serde_json::from_value(serde_json::json!({
            "Driver":"overlay","Internal":false,"Attachable":true,"ConfigFrom":{"Network":""},
            "Options":{"com.docker.network.driver.overlay.vxlanid_list":"4100"}
        }))
        .expect("the json decodes");
        assert!(BollardDocker::network_configuration_matches(&network));
        network
            .config_from
            .as_mut()
            .expect("the field is set")
            .network = Some("external-template".into());
        assert!(!BollardDocker::network_configuration_matches(&network));
        network.config_from = None;
        assert!(BollardDocker::network_configuration_matches(&network));
    }

    #[test]
    fn shared_prefix_does_not_include_foreign_canonical_resources() {
        let prefix = "a".repeat(42);
        let app = EnvironmentId::parse(format!("{prefix}-one")).expect("the environment id parses");
        let foreign =
            EnvironmentId::parse(format!("{prefix}-two")).expect("the environment id parses");
        assert_eq!(
            docker_resource_readable_prefix(&app),
            docker_resource_readable_prefix(&foreign)
        );
        for (kind, logical_name) in [
            (ResourceKind::Network, None),
            (ResourceKind::Network, Some("ingress")),
            (ResourceKind::Service, Some("web")),
        ] {
            let mut labels = BTreeMap::from([(APPLICATION_LABEL.into(), foreign.to_string())]);
            if kind == ResourceKind::Service
                && let Some(logical_name) = logical_name
            {
                labels.insert(SERVICE_LABEL.into(), logical_name.into());
            }
            let foreign_name = docker_resource_name(&foreign, kind, logical_name);
            assert!(!BollardDocker::relevant(&foreign_name, &labels, &app));
            let own_name = docker_resource_name(&app, kind, logical_name);
            assert!(BollardDocker::relevant(&own_name, &labels, &app));
            assert!(BollardDocker::relevant(&own_name, &BTreeMap::new(), &app));
        }
    }
}
