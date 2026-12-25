//! Application-owned routes, each a row added and edited in a dialog, with
//! the state of its deployments, and where each deployed route stands with
//! DNS and HTTPS.
use super::super::confirm;
use super::super::ui::{FormModal, Tone, empty, route_name};
use super::{RowDialog, editor};
use crate::form;
use leptos::prelude::*;
use piqueld_client::{
    Hostname, Redirect, RedirectStatus, Route, Visibility,
    edit::ApplicationEdit,
    system::{DnsRecordState, PublicIngressStatus, RouteState, RouteStatus},
};

/// One route as the dialog edits it. Domain vs Tailnet and service vs
/// redirect keep their fields so switching between modes does not discard
/// typed values.
#[derive(Clone, PartialEq)]
struct RouteDraft {
    /// Whether the route uses a Tailscale Service (`<service>.<tailnet>.ts.net`)
    /// rather than a custom domain hostname.
    tailnet: bool,
    /// The custom domain hostname when `tailnet` is false.
    hostname: String,
    /// The Tailscale Service label (e.g. `notes` or `notes-${{ env.slug }}`)
    /// when `tailnet` is true.
    tailnet_name: String,
    /// The `<tailnet>.ts.net` domain appended to `tailnet_name`.
    tailnet_domain: Option<String>,
    /// Optional stable name; empty when unnamed.
    name: String,
    /// Who may reach the route.
    visibility: Visibility,
    /// Whether the destination is a redirect rather than a service.
    redirect: bool,
    /// Name of the destination service.
    service: String,
    /// The destination service's port, as typed.
    port: String,
    /// Space-separated TCP ports on this Tailscale Service.
    tcp_ports: String,
    /// The redirect's target URL.
    to: String,
    /// The redirect's HTTP status code, as typed.
    status: String,
    /// Whether the redirect keeps the request's path.
    preserve_path: bool,
}

impl Default for RouteDraft {
    fn default() -> Self {
        Self {
            tailnet: false,
            hostname: String::new(),
            tailnet_name: String::new(),
            tailnet_domain: None,
            name: String::new(),
            visibility: Visibility::Private,
            redirect: false,
            service: String::new(),
            port: "3000".into(),
            tcp_ports: String::new(),
            to: String::new(),
            status: u16::from(RedirectStatus::PermanentRedirect).to_string(),
            preserve_path: true,
        }
    }
}

impl RouteDraft {
    /// The route input, or a message when a field is invalid.
    fn route(self) -> Result<Route, &'static str> {
        let (hostname, visibility) = if self.tailnet {
            let service = self.tailnet_name.trim();
            if service.is_empty() {
                return Err("Enter a Tailnet name for the Tailscale Service");
            }
            let domain = self
                .tailnet_domain
                .as_deref()
                .ok_or("Tailnet domain is not known yet; wait for the apps node to join")?;
            let full = format!("{service}.{domain}");
            if Hostname::split_tailnet_route(&full).is_none() {
                return Err(
                    "Tailnet name must be a single DNS label (letters, digits, and hyphens)",
                );
            }
            (full, Visibility::Private)
        } else {
            (self.hostname, self.visibility)
        };
        let name = Some(self.name).filter(|name| !name.is_empty());
        let route = if self.redirect {
            let status = form::parse(
                &self.status,
                || "Redirect status must be 301, 302, 303, 307, or 308",
            )?;
            Route::redirect(
                hostname,
                visibility,
                Redirect {
                    to: self.to.into(),
                    status,
                    preserve_path: self.preserve_path,
                },
            )
        } else {
            let port = if visibility == Visibility::Private
                && self.port.is_empty()
                && !self.tcp_ports.trim().is_empty()
            {
                None
            } else {
                Some(form::parse::<u16, _>(
                    &self.port,
                    || "Route port must be between 1 and 65535",
                )?)
            };
            let mut route = Route::service(hostname, visibility, self.service, port);
            if visibility == Visibility::Private {
                route.tcp_ports = self
                    .tcp_ports
                    .split_whitespace()
                    .map(|value| {
                        form::parse(
                            value,
                            || "Enter space-separated ports such as 587 993:1993+proxy",
                        )
                    })
                    .collect::<Result<_, _>>()?;
            }
            route
        };
        Ok(route.named(name))
    }
}

impl From<Route> for RouteDraft {
    fn from(route: Route) -> Self {
        let raw_hostname = route.hostname.to_string();
        let (tailnet, hostname, tailnet_name, tailnet_domain) =
            if let Some((service, domain)) = Hostname::split_tailnet_route(&raw_hostname) {
                (
                    true,
                    raw_hostname.clone(),
                    service.to_owned(),
                    Some(domain.to_string()),
                )
            } else {
                (false, raw_hostname, String::new(), None)
            };
        let mut draft = Self {
            tailnet,
            hostname,
            tailnet_name,
            tailnet_domain,
            name: route.name.unwrap_or_default(),
            visibility: if tailnet {
                Visibility::Private
            } else {
                route.visibility
            },
            tcp_ports: route
                .tcp_ports
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(" "),
            service: route.service.unwrap_or_default(),
            ..Self::default()
        };
        if let Some(port) = route.port {
            draft.port = port.to_string();
        } else if !draft.tcp_ports.is_empty() {
            draft.port.clear();
        }
        if let Some(redirect) = route.redirect {
            draft.redirect = true;
            draft.to = redirect.to.to_string();
            draft.status = redirect.status.to_string();
            draft.preserve_path = redirect.preserve_path;
        }
        draft
    }
}

/// Where a saved route leads, in a few words.
fn destination(route: &Route) -> String {
    match &route.redirect {
        Some(redirect) => format!(
            "redirects to {} ({}{})",
            redirect.to,
            redirect.status,
            if redirect.preserve_path {
                ", keeping the path"
            } else {
                ""
            }
        ),
        None => format!(
            "to service {}{}{}",
            route.service.as_deref().unwrap_or("?"),
            route
                .port
                .map_or_else(String::new, |port| format!(", port {port}")),
            if route.tcp_ports.is_empty() {
                String::new()
            } else {
                format!(
                    " + TCP {}",
                    route
                        .tcp_ports
                        .iter()
                        .map(ToString::to_string)
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            },
        ),
    }
}

/// Badge tone of a deployed route's HTTPS state, neutral for one this
/// dashboard doesn't know.
fn route_tone(state: &str) -> Tone {
    match RouteState::parse(state) {
        Some(RouteState::Ready) => Tone::Ok,
        Some(RouteState::Failed) => Tone::Bad,
        Some(RouteState::Pending) => Tone::Pending,
        Some(RouteState::Disabled) | None => Tone::Neutral,
    }
}

/// Badge tone of a route's DNS record state.
const fn dns_tone(state: DnsRecordState) -> Tone {
    match state {
        DnsRecordState::Managed => Tone::Ok,
        DnsRecordState::Pending => Tone::Pending,
        DnsRecordState::DnsConflict => Tone::Bad,
        DnsRecordState::Manual | DnsRecordState::Tailscale => Tone::Neutral,
    }
}

/// Whether `deployed` serves the saved `route`: the same name when the route
/// has one, else the same hostname (a hostname with a variable renders
/// differently in each environment, which is what names are for).
fn serves(deployed: &RouteStatus, route: &Route) -> bool {
    match &route.name {
        Some(name) => deployed.name.as_ref().map(ToString::to_string).as_ref() == Some(name),
        None => deployed.hostname == route.hostname.to_string(),
    }
}

/// Route editor: one row per saved route, with the state of each of its
/// deployments, added and edited in a dialog that saves at once. Below it,
/// every deployed route's DNS and HTTPS state, from the dashboard readiness
/// signal.
#[component]
pub(super) fn RouteSettings() -> impl IntoView {
    let context = editor();
    let dialog = RowDialog::<RouteDraft>::new("routes");
    let draft = dialog.draft;
    let readiness = context.signals().readiness;
    let tailnet_domain = Signal::derive(move || {
        readiness
            .get()
            .and_then(|status| status.ingress.private.tailnet())
            .map(|domain| domain.to_string())
    });
    let effective_tailnet = Signal::derive(move || {
        draft
            .with(|route| route.tailnet_domain.clone())
            .or_else(|| tailnet_domain.get())
    });
    let deployed = Memo::new(move |_| {
        readiness.get().map_or_default(|status| {
            context.saved.with(|saved| {
                status
                    .ingress
                    .routes
                    .into_iter()
                    .filter_map(|route| {
                        saved
                            .deployable(route.environment_id.as_str())
                            .map(|environment| (environment.name.to_string(), route))
                    })
                    .collect::<Vec<_>>()
            })
        })
    });
    let save = move |routes| dialog.save(ApplicationEdit::Routes(routes));
    let remove = move |index: usize| {
        confirm(
            "Remove route",
            "Remove this route from the saved configuration? It is served until the next deployment.",
            move || {
                save(RowDialog::without(context.manifest().spec.routes, index));
            },
        );
    };
    view! {
        <div class="stack">
            <section class="card">
                <header>
                    <div>
                        <h3>"Routes"</h3>
                        <p>
                            "Hostnames that reach a service of this application, or redirect elsewhere. A public route is reachable from the internet; a private one, the default, only from the tailnet. Save a route, then deploy to serve it."
                        </p>
                    </div>
                    {dialog.add_button("Add route", || false)}
                </header>
                <div class="stack-sm">
                    {move || {
                        readiness.get().and_then(|status| {
                            let ingress = status.ingress;
                            let notice = match (ingress.public == PublicIngressStatus::Off, ingress.private.enabled) {
                                (true, false) => "Public and private traffic are off. Save and deploy routes here, then turn them on in Settings to serve them.",
                                (true, true) => "Public traffic is off. Turn on Public traffic in Settings to serve public routes.",
                                (false, false) => "Private traffic is off. Turn on Private traffic in Settings to serve private routes on the tailnet.",
                                (false, true) => return None,
                            };
                            Some(Tone::Info.notice(notice))
                        })
                    }}
                    {move || {
                        let routes = context.manifest().spec.routes;
                        if routes.is_empty() {
                            return empty("No routes yet. Add one to reach a service by hostname.");
                        }
                        let deployed = deployed.get();
                        view! {
                            <ul class="list" aria-label="Routes">
                                {routes
                                    .into_iter()
                                    .enumerate()
                                    .map(|(index, route)| {
                                        let states = deployed
                                            .iter()
                                            .filter(|(_, status)| serves(status, &route))
                                            .map(|(environment, status)| {
                                                view! {
                                                    <span class="route-state" title={status.message.clone()}>
                                                        {environment.clone()}
                                                        {route_tone(&status.state).badge(
                                                            status.state.clone(),
                                                        )}
                                                    </span>
                                                }
                                            })
                                            .collect_view();
                                        let edited = RouteDraft::from(route.clone());
                                        view! {
                                            <li class="list-row">
                                                <span class="title">
                                                    {route.hostname.to_string()}
                                                    <small>{destination(&route)}</small>
                                                </span>
                                                {route
                                                    .name
                                                    .clone()
                                                    .map(|name| view! { <span class="tag">{name}</span> })}
                                                {Tone::Neutral.badge(route.visibility.to_string())}
                                                <span class="route-states">{states}</span>
                                                {dialog.row_actions(index, edited, move || remove(index))}
                                            </li>
                                        }
                                    })
                                    .collect_view()}
                            </ul>
                        }
                            .into_any()
                    }}
                </div>
                <FormModal
                    title={dialog.title("Add route", "Edit route")}
                    opened={dialog.opened}
                    busy={context.busy}
                    error={context.error}
                    submit={dialog.title("Add route", "Save route")}
                    on_submit={Callback::new(move |()| {
                        match draft.get_untracked().route() {
                            Ok(route) => save(dialog.apply_row(context.manifest().spec.routes, route)),
                            Err(message) => context.set_error(Some(message.into())),
                        }
                    })}
                >
                    <Show when={move || effective_tailnet.get().is_some()}>
                        <div class="field">
                            <span>"Address"</span>
                            <div class="segmented" role="radiogroup" aria-label="Address">
                                <label>
                                    <input
                                        type="radio"
                                        name="route-address-kind"
                                        prop:checked={move || draft.with(|r| !r.tailnet)}
                                        on:change={move |_| {
                                            draft.update(|r| r.tailnet = false);
                                        }}
                                    />
                                    "Domain"
                                </label>
                                <label>
                                    <input
                                        type="radio"
                                        name="route-address-kind"
                                        prop:checked={move || draft.with(|r| r.tailnet)}
                                        on:change={move |_| {
                                            let domain = effective_tailnet.get_untracked();
                                            draft.update(|r| {
                                                r.tailnet = true;
                                                r.visibility = Visibility::Private;
                                                if r.tailnet_name.is_empty()
                                                    && let Some((service, parsed)) =
                                                        Hostname::split_tailnet_route(&r.hostname)
                                                {
                                                    r.tailnet_name = service.to_owned();
                                                    if r.tailnet_domain.is_none() {
                                                        r.tailnet_domain = Some(parsed.to_string());
                                                    }
                                                }
                                                if r.tailnet_domain.is_none() {
                                                    r.tailnet_domain = domain;
                                                }
                                            });
                                        }}
                                    />
                                    "Tailnet"
                                </label>
                            </div>
                        </div>
                    </Show>
                    <Show
                        when={move || draft.with(|r| r.tailnet)}
                        fallback={move || {
                            view! {
                                <label class="field">
                                    <span>"Hostname"</span>
                                    <input
                                        type="text"
                                        placeholder="app.example.com"
                                        prop:value={move || draft.with(|r| r.hostname.clone())}
                                        on:input={move |event| {
                                            draft.update(|r| r.hostname = event_target_value(&event));
                                        }}
                                    />
                                </label>
                                <p class="hint">
                                    "A wildcard such as *.example.com routes every name one label below it. ${{ vars.<name> }} takes a variable, so each environment gets its own hostname."
                                </p>
                            }
                        }}
                    >
                        <label class="field">
                            <span>"Tailnet name"</span>
                            <span class="input-affix">
                                <input
                                    type="text"
                                    placeholder="notes"
                                    autocomplete="off"
                                    spellcheck="false"
                                    prop:value={move || draft.with(|r| r.tailnet_name.clone())}
                                    on:input={move |event| {
                                        let domain = effective_tailnet.get_untracked();
                                        draft.update(|r| {
                                            r.tailnet_name = event_target_value(&event);
                                            if r.tailnet_domain.is_none() {
                                                r.tailnet_domain = domain;
                                            }
                                        });
                                    }}
                                />
                                <span class="input-affix-suffix">
                                    {move || {
                                        effective_tailnet
                                            .get()
                                            .map_or_default(|domain| format!(".{domain}"))
                                    }}
                                </span>
                            </span>
                        </label>
                        <p class="hint">
                            "Creates Tailscale Service "
                            <code>
                                {move || {
                                    let typed = draft.with(|r| r.tailnet_name.trim().to_owned());
                                    if typed.is_empty() {
                                        "svc:notes".to_owned()
                                    } else {
                                        format!("svc:{typed}")
                                    }
                                }}
                            </code>
                            ", reachable only on your tailnet. Use "
                            <code>"${{ env.slug }}"</code>
                            " to give each environment or preview its own."
                        </p>
                    </Show>
                    <div class="form-grid">
                        <label class="field">
                            <span>"Name"</span>
                            <input
                                type="text"
                                placeholder="optional"
                                prop:value={move || draft.with(|r| r.name.clone())}
                                on:input={move |event| {
                                    draft.update(|r| r.name = event_target_value(&event));
                                }}
                            />
                        </label>
                        <label class="field">
                            <span>"Visibility"</span>
                            <select
                                disabled={move || draft.with(|r| r.tailnet)}
                                prop:value={move || draft.with(|r| r.visibility).to_string()}
                                on:change={move |event| {
                                    if let Ok(visibility) = event_target_value(&event).parse() {
                                        draft.update(|r| r.visibility = visibility);
                                    }
                                }}
                            >
                                <option value="private">"Private"</option>
                                <option value="public">"Public"</option>
                            </select>
                        </label>
                    </div>
                    <p class="hint">
                        "A name selects the same route in every environment and preview, whatever hostname it renders."
                    </p>
                    <label class="field">
                        <span>"Destination"</span>
                        <select
                            prop:value={move || {
                                if draft.with(|r| r.redirect) { "redirect" } else { "service" }
                            }}
                            on:change={move |event| {
                                draft
                                    .update(|r| {
                                        r.redirect = event_target_value(&event) == "redirect";
                                    });
                            }}
                        >
                            <option value="service">"A service"</option>
                            <option value="redirect">"A redirect"</option>
                        </select>
                    </label>
                    <Show
                        when={move || draft.with(|r| r.redirect)}
                        fallback={move || {
                            view! {
                                <div class="form-grid">
                                    <label class="field">
                                        <span>"Service"</span>
                                        <select
                                            prop:value={move || draft.with(|r| r.service.clone())}
                                            on:change={move |event| {
                                                draft.update(|r| r.service = event_target_value(&event));
                                            }}
                                        >
                                            {context.service_options()}
                                        </select>
                                    </label>
                                    <label class="field">
                                        <span>"HTTP port"</span>
                                        <input
                                            type="number"
                                            min="1"
                                            max="65535"
                                            prop:value={move || draft.with(|r| r.port.clone())}
                                            on:input={move |event| {
                                                draft.update(|r| r.port = event_target_value(&event));
                                            }}
                                        />
                                    </label>
                                    <Show when=move || draft.with(|r| r.tailnet || r.visibility == Visibility::Private)>
                                        <label class="field">
                                            <span>"Additional TCP ports"</span>
                                            <input type="text" placeholder="587 993"
                                                prop:value=move || draft.with(|r| r.tcp_ports.clone())
                                                on:input=move |event| draft.update(|r| r.tcp_ports = event_target_value(&event))
                                            />
                                            <small>"Use 587 or 993:1993+proxy for PROXY v2. Leave HTTP port empty for TCP only."</small>
                                        </label>
                                    </Show>
                                </div>
                            }
                        }}
                    >
                        <label class="field">
                            <span>"Redirect to"</span>
                            <input
                                type="url"
                                placeholder="https://example.com"
                                prop:value={move || draft.with(|r| r.to.clone())}
                                on:input={move |event| {
                                    draft.update(|r| r.to = event_target_value(&event));
                                }}
                            />
                        </label>
                        <div class="form-grid">
                            <label class="field">
                                <span>"Status"</span>
                                <select
                                    prop:value={move || draft.with(|r| r.status.clone())}
                                    on:change={move |event| {
                                        draft.update(|r| r.status = event_target_value(&event));
                                    }}
                                >
                                    <option value="308">"308 Permanent"</option>
                                    <option value="301">"301 Moved permanently"</option>
                                    <option value="307">"307 Temporary"</option>
                                    <option value="302">"302 Found"</option>
                                    <option value="303">"303 See other"</option>
                                </select>
                            </label>
                            <label class="checkbox">
                                <input
                                    type="checkbox"
                                    prop:checked={move || draft.with(|r| r.preserve_path)}
                                    on:change={move |event| {
                                        draft
                                            .update(|r| r.preserve_path = event_target_checked(&event));
                                    }}
                                />
                                "Keep path and query"
                            </label>
                        </div>
                    </Show>
                </FormModal>
            </section>
            {move || {
                let deployed = deployed.get();
                (!deployed.is_empty()).then(|| deployed_routes(deployed))
            }}
        </div>
    }
}

/// The application's deployed routes in every environment and preview, with
/// the DNS records each needs and its DNS and HTTPS state. HTTPS readiness
/// is probed independently of application rollout.
fn deployed_routes(routes: Vec<(String, RouteStatus)>) -> AnyView {
    view! {
        <section class="card card-flush">
            <header>
                <div>
                    <h3>"Where routes are served"</h3>
                    <p>
                        "Each deployed route, the DNS records its hostname needs, and whether HTTPS answers on it."
                    </p>
                </div>
            </header>
            <table class="table">
                <thead>
                    <tr>
                        <th>"Hostname"</th>
                        <th>"Environment"</th>
                        <th>"Visibility"</th>
                        <th>"Destination"</th>
                        <th>"DNS records"</th>
                        <th>"DNS"</th>
                        <th>"HTTPS"</th>
                        <th>"Details"</th>
                    </tr>
                </thead>
                <tbody>
                    {routes
                        .into_iter()
                        .map(|(environment, route)| {
                            let destination = route.destination();
                            view! {
                                <tr>
                                    <td>
                                        <strong>{route.hostname}</strong>
                                        {route
                                            .name
                                            .map(|name| {
                                                view! {
                                                    " "
                                                    <span class="tag">{route_name(Some(name))}</span>
                                                }
                                            })}
                                    </td>
                                    <td>{environment}</td>
                                    <td>{route.visibility.to_string()}</td>
                                    <td>
                                        <code>{destination}</code>
                                    </td>
                                    <td>
                                        <code>{route.dns.to_string()}</code>
                                    </td>
                                    <td>
                                        {dns_tone(route.dns_state).badge(
                                            route.dns_state.to_string(),
                                        )}
                                    </td>
                                    <td>{route_tone(&route.state).badge(route.state.clone())}</td>
                                    <td class="muted">{route.message}</td>
                                </tr>
                            }
                        })
                        .collect_view()}
                </tbody>
            </table>
        </section>
    }
    .into_any()
}
