//! The machine form's draft: a machine's settings as text the dashboard's
//! fields edit, and the request saving them.
use piqueld_client::system::{
    Machine, MachineName, MachineSettings, MachineState, PreviewCapacity,
};

/// Bytes in a mebibyte, the unit the form takes memory in.
const MEBIBYTE: u64 = 1024 * 1024;

/// A machine's settings as the form edits them. Limits are text: empty is
/// no limit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MachineDraft {
    /// Its name.
    pub name: String,
    /// Whether it edits an existing machine, whose name is fixed.
    pub existing: bool,
    /// Its Docker Engine, `tcp://host:port`; empty for the host.
    pub docker: String,
    /// Whether it runs previews.
    pub previews: bool,
    /// Millicores of CPU previews may reserve.
    pub cpu_millis: String,
    /// Mebibytes of memory previews may reserve.
    pub memory_mib: String,
    /// How many previews may run.
    pub max_previews: String,
    /// Its priority.
    pub priority: String,
    /// Whether placement may choose it.
    pub state: MachineState,
    /// Whether it alerts when it's unavailable.
    pub alert: bool,
}

impl MachineDraft {
    /// The draft of `machine`, or of a new machine: active, alerting, and
    /// running previews without limits.
    #[must_use]
    pub fn new(machine: Option<&Machine>) -> Self {
        let text = |value: Option<u64>| value.map_or_default(|value| value.to_string());
        let settings = machine.map(|machine| &machine.settings);
        let capacity = settings.and_then(|settings| settings.previews.as_ref());
        Self {
            name: machine.map_or_else(String::new, |machine| machine.name.to_string()),
            existing: machine.is_some(),
            docker: settings
                .and_then(|settings| settings.docker.as_ref())
                .map_or_default(ToString::to_string),
            previews: settings.is_none_or(|settings| settings.previews.is_some()),
            cpu_millis: text(
                capacity
                    .and_then(|capacity| capacity.cpu_millis)
                    .map(u64::from),
            ),
            memory_mib: text(
                capacity
                    .and_then(|capacity| capacity.memory_bytes)
                    .map(|bytes| bytes / MEBIBYTE),
            ),
            max_previews: text(
                capacity
                    .and_then(|capacity| capacity.previews)
                    .map(u64::from),
            ),
            priority: settings.map_or(0, |settings| settings.priority).to_string(),
            state: settings.map_or_default(|settings| settings.state),
            alert: settings.is_none_or(|settings| settings.alert),
        }
    }

    /// Whether it edits the host, which has no engine endpoint or alerts.
    #[must_use]
    pub fn is_host(&self) -> bool {
        MachineName::parse(self.name.trim()).is_ok_and(|name| name.is_host())
    }

    /// The machine's name and the settings saving it, or why they can't be
    /// saved.
    ///
    /// # Errors
    /// An invalid name or endpoint, or a limit or priority that isn't a
    /// whole number in range.
    pub fn request(&self) -> Result<(MachineName, MachineSettings), String> {
        let name = MachineName::parse(self.name.trim()).map_err(|error| error.to_string())?;
        let docker = match self.docker.trim() {
            "" => None,
            docker => Some(
                docker
                    .to_owned()
                    .try_into()
                    .map_err(|error| format!("Docker Engine: {error}"))?,
            ),
        };
        let previews = self
            .previews
            .then(|| {
                Ok::<_, String>(PreviewCapacity {
                    cpu_millis: Self::limit("CPU", &self.cpu_millis)?,
                    memory_bytes: Self::limit::<u64>("Memory", &self.memory_mib)?
                        .map(|mib| mib.saturating_mul(MEBIBYTE)),
                    previews: Self::limit("Previews", &self.max_previews)?,
                })
            })
            .transpose()?;
        let priority =
            self.priority.trim().parse().map_err(|error| {
                format!("Priority must be a whole number from 0 to 65535: {error}")
            })?;
        Ok((
            name,
            MachineSettings {
                docker,
                previews,
                priority,
                state: self.state,
                alert: self.alert && !self.is_host(),
            },
        ))
    }

    /// The limit typed in `value`, `label` naming its field: none when empty.
    fn limit<T: std::str::FromStr>(label: &str, value: &str) -> Result<Option<T>, String> {
        match value.trim() {
            "" => Ok(None),
            value => value.parse().map(Some).map_err(|_unparsed| {
                format!("{label} must be a whole number, or empty for no limit")
            }),
        }
    }
}

#[cfg(test)]
mod tests;
