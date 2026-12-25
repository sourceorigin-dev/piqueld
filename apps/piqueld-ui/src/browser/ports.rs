//! The Ports tab of installation settings.
use super::{
    UserError, environment_href,
    management::port_state,
    observability::Refresh,
    ui::{Tone, empty, loaded},
};
use leptos::prelude::*;
use leptos_router::components::A;
use piqueld_client::{Client, HostPorts};
use std::collections::BTreeMap;

pub(super) fn inventory() -> impl IntoView {
    let refresh = Refresh::every(super::settings::REFRESH);
    let data = LocalResource::new(move || {
        refresh.track();
        async move { Client::browser().host_ports().await.user_error() }
    });
    view! {
        <div class="stack">
            <div class="form-actions">
                <button class="btn btn-sm" on:click=move |_| refresh.request()>"Refresh ports"</button>
            </div>
            {loaded(data, "Loading TCP ports…", report)}
        </div>
    }
}

fn report(host: HostPorts) -> AnyView {
    let mut listeners = BTreeMap::<u16, Vec<String>>::new();
    for &number in &host.reserved {
        listeners.entry(number).or_default();
    }
    let missing = host.ipv4.is_none() || host.ipv6.is_none();
    for socket in host.ipv4.into_iter().chain(host.ipv6).flatten() {
        if let Ok(address) = socket.parse::<std::net::SocketAddr>() {
            listeners.entry(address.port()).or_default().push(socket);
        }
    }
    let sockets = listeners.into_iter().map(|(number, sockets)| {
        let owner = if host.reserved.contains(&number) {
            if matches!(number,80|443) { "Gateway" } else { "Docker Swarm" }
        } else { "—" };
        let status = if sockets.is_empty() {
            if missing { "Unknown" } else { "No listener" }
        } else { "Listening" };
        view! {<tr><td><strong>{number}</strong></td><td>{owner}</td><td>{status}</td><td><code>{sockets.join(", ")}</code></td></tr>}
    }).collect_view();
    let mut rows = Vec::new();
    for env in host.environments {
        let href = format!(
            "{}?tab=settings#host-ports",
            environment_href(env.application_id.as_str(), env.id.as_str())
        );
        let name = format!("{} / {}", env.application, env.environment);
        let link = || {
            let label = name.clone();
            view! {<A href=href.clone()>{label.clone()}</A>}
        };
        if env.ports.bindings.is_empty() {
            rows.push((None, view! {<tr><td>"—"</td><td>{link()}</td><td colspan="3">{if env.observed {"No grants or declarations"} else {"Docker unavailable"}}</td></tr>}.into_any()));
        }
        for binding in env.ports.bindings {
            let number = binding.published;
            let grant = env.ports.granted.contains(&number);
            let (tone, state) = if env.observed {
                port_state(binding.state)
            } else {
                (Tone::Warn, "Docker unavailable")
            };
            let target = binding.service.zip(binding.target).map_or_else(
                || "—".into(),
                |(service, port)| {
                    format!(
                        "{service}:{port}{}",
                        if binding.proxy_protocol {
                            " · PROXY v2"
                        } else {
                            ""
                        }
                    )
                },
            );
            rows.push((Some(number),view! {
                <tr><td><strong>{number}</strong></td><td>{link()}</td><td><code>{target}</code></td>
                <td>{if grant {"Granted"} else {"Not granted"}}</td><td>{tone.badge(state)}</td></tr>
            }.into_any()));
        }
    }
    let private = host
        .private
        .into_iter()
        .map(|entry| {
            view! {
                <tr><td><code>{format!("{}:{}",entry.hostname,entry.port)}</code></td>
                <td>{format!("{} / {}",entry.application,entry.environment)}</td>
                <td><code>{format!("{}:{}",entry.service,entry.target)}</code></td>
                <td>{if entry.proxy_protocol {"PROXY v2"}else{"None"}}</td></tr>
            }
        })
        .collect_view();
    rows.sort_by_key(|(port, _)| (port.is_none(), *port));
    view! {
        <section class="card card-flush">
            <header><div><h3>"Host port grants"</h3><p>"Select an environment to grant or revoke TCP ports. Only applications you can read appear here."</p></div></header>
            {if rows.is_empty(){empty("No readable environments.")} else {view! {
                <table class="table"><thead><tr><th>"Port"</th><th>"Environment"</th><th>"Destination"</th><th>"Grant"</th><th>"Service"</th></tr></thead>
                <tbody>{rows.into_iter().map(|(_,row)|row).collect_view()}</tbody></table>
            }.into_any()}}
        </section>
        <section class="card card-flush">
            <header><div><h3>"Private TCP routes"</h3><p>"Applied routes, including previews. Tailnet policy controls who can connect."</p></div></header>
            {if private.is_empty(){empty("No private TCP routes.")} else {view! {
                <table class="table"><thead><tr><th>"Address"</th><th>"Environment"</th><th>"Destination"</th><th>"Header"</th></tr></thead>
                <tbody>{private}</tbody></table>
            }.into_any()}}
        </section>
        <section class="card card-flush">
            <header><div><h3>"TCP listeners"</h3><p>"Local sockets on the daemon host. Docker may forward traffic without a socket. Firewalls determine which addresses clients can reach."</p></div></header>
            {missing.then(|| Tone::Warn.notice("One or more TCP socket tables are unavailable."))}
            <table class="table"><thead><tr><th>"Port"</th><th>"Reserved for"</th><th>"Socket"</th><th>"Local addresses"</th></tr></thead><tbody>{sockets}</tbody></table>
        </section>
    }.into_any()
}
