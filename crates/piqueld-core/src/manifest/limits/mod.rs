//! How the installation-wide preview limits, the daemon's `previews`
//! settings, bound what a preview deploys.

use super::{NormalizedApplication, ValidatedResourceLimits, ValidatedRoute};
pub use crate::settings::PreviewLimits;
use crate::{ApiErrorCode, DiagnosticSeverity, PlanDiagnostic};

impl PreviewLimits {
    /// Removes TCP listeners disallowed for preview `slug`. Returns true to retain the route.
    #[must_use]
    pub fn restrict_route(&self, route: &mut ValidatedRoute, slug: &str) -> bool {
        if self.private_tcp
            && route
                .hostname
                .as_str()
                .split_once('.')
                .is_some_and(|(label, _)| label == slug)
        {
            return true;
        }
        route.tcp_ports.clear();
        route.target.serves_http()
    }

    /// Bounds a preview's rendered services: each CPU or memory limit a
    /// service leaves unset gets its default, and replicas above
    /// `max_replicas` are capped. Explicit limits are kept. Returns a
    /// warning for every service it changed.
    ///
    /// ```text
    /// web: replicas 3, no limits -> replicas 1, 500 millicores, 536870912 bytes
    ///   preview_limits_defaulted, preview_replicas_capped
    /// db:  replicas 1, 2000 millicores -> unchanged CPU, default memory
    ///   preview_limits_defaulted
    /// ```
    pub(crate) fn bound(
        &self,
        application: &mut NormalizedApplication,
        slug: &str,
    ) -> Vec<PlanDiagnostic> {
        let mut warnings = Vec::new();
        application.spec.routes.retain_mut(|route| {
            let requested = !route.tcp_ports.is_empty();
            let keep = self.restrict_route(route,slug);
            if requested && route.tcp_ports.is_empty() {
                warnings.push(PlanDiagnostic::new(ApiErrorCode::PreviewTcpDisabled,DiagnosticSeverity::Warning,route.hostname.as_str(),
                    format!("{}: private TCP ports require previews.private_tcp and a hostname starting with {slug}.",route.hostname)));
            }
            keep
        });
        for service in &mut application.spec.services {
            let warning = |code: ApiErrorCode, message: String| {
                PlanDiagnostic::new(
                    code,
                    DiagnosticSeverity::Warning,
                    service.name.as_str(),
                    message,
                )
            };
            let resources = service.resources.get_or_insert(ValidatedResourceLimits {
                cpu_millis: None,
                memory_bytes: None,
            });
            let mut defaulted = Vec::new();
            if resources.cpu_millis.is_none() {
                resources.cpu_millis = Some(self.default_cpu_millis);
                defaulted.push(format!("{} millicores of CPU", self.default_cpu_millis));
            }
            if resources.memory_bytes.is_none() {
                resources.memory_bytes = Some(self.default_memory_bytes);
                defaulted.push(format!("{} bytes of memory", self.default_memory_bytes));
            }
            if !defaulted.is_empty() {
                warnings.push(warning(
                    ApiErrorCode::PreviewLimitsDefaulted,
                    format!(
                        "{} runs with the previews default of {}, since its manifest sets no limit",
                        service.name,
                        defaulted.join(" and ")
                    ),
                ));
            }
            if service.replicas > self.max_replicas {
                warnings.push(warning(
                    ApiErrorCode::PreviewReplicasCapped,
                    format!(
                        "{} asks for {} replicas; previews run at most {} (previews.max_replicas)",
                        service.name, service.replicas, self.max_replicas
                    ),
                ));
                service.replicas = self.max_replicas;
            }
        }
        warnings
    }
}

#[cfg(test)]
mod tests;
