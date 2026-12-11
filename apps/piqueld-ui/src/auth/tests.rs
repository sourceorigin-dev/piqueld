use super::*;
use piqueld_client::{
    access::{AppPermission, GlobalPermission},
    auth::{HostOperator, Principal, User},
};

fn app(id: &str) -> ApplicationId {
    ApplicationId::parse(id).expect("the application id parses")
}

fn session(principal: Principal) -> Session {
    Session {
        principal,
        grants: Grants::default(),
        scoped: false,
    }
}

fn alice() -> Session {
    session(Principal::User(User {
        id: "alice-id".into(),
        username: "alice".into(),
        display_name: String::new(),
    }))
}

fn grants(list: &[(Permission, Scope)]) -> Grants {
    let mut grants = Grants::default();
    for (permission, scope) in list {
        grants
            .grant(*permission, scope)
            .expect("the permission is granted");
    }
    grants
}

const READ: Permission = Permission::App(AppPermission::Read);
const DEPLOY: Permission = Permission::App(AppPermission::Deploy);
const MANAGE: Permission = Permission::Global(GlobalPermission::AccountsManage);

#[test]
fn invite_links_are_recognized_only_by_their_exact_prefix() {
    assert_eq!(
        Invite::parse("#operator=s3cret"),
        Some(Invite::Operator("s3cret".into()))
    );
    assert_eq!(
        Invite::parse("#enroll=abc"),
        Some(Invite::Enrollment("abc".into()))
    );
    for fragment in ["", "#invite", "#device=ABCD-EFGH", "#enrollment=abc"] {
        assert_eq!(Invite::parse(fragment), None, "{fragment}");
    }
}

#[test]
fn a_secret_link_wins_over_setup_and_an_existing_session() {
    let invite = Invite::Operator("secret".into());
    let page = SignInPage::new(Some(invite.clone()), false, Some(&alice()), "");
    assert_eq!(page, SignInPage::Redeem(invite));
    assert_eq!(SignInPage::new(None, false, None, ""), SignInPage::Setup);
}

#[test]
fn the_device_fragment_opens_approval_once_signed_in_as_an_account() {
    let alice = alice();
    let page = |fragment| SignInPage::new(None, true, Some(&alice), fragment);
    let approval = |code: &str| SignInPage::DeviceApproval {
        who: "alice".into(),
        code: code.into(),
    };
    assert_eq!(page("#device"), approval(""));
    assert_eq!(page("#device="), approval(""));
    assert_eq!(page("#device=ABCD-EFGH"), approval("ABCD-EFGH"));
    let signed_in = SignInPage::SignedIn {
        who: "alice".into(),
    };
    assert_eq!(page("#devices"), signed_in);
    assert_eq!(page(""), signed_in);
    assert_eq!(
        SignInPage::new(None, true, None, "#device=ABCD-EFGH"),
        SignInPage::SignIn
    );
}

#[test]
fn the_host_operator_cannot_approve_cli_logins() {
    let operator = session(Principal::Operator(HostOperator { uid: 0 }));
    assert_eq!(
        SignInPage::new(None, true, Some(&operator), "#device=ABCD-EFGH"),
        SignInPage::OperatorCannotApprove
    );
    assert_eq!(
        SignInPage::new(None, true, Some(&operator), ""),
        SignInPage::SignedIn {
            who: "Host operator".into()
        }
    );
}

#[test]
fn device_request_age_rounds_down_to_whole_minutes() {
    let request = |age| DeviceRequest {
        user_code: "ABCD-EFGH".into(),
        requester: None,
        age,
        expires_in: 600,
        grants: None,
        confirms: None,
    };
    for (age, label) in [
        (59, "less than a minute ago"),
        (60, "1 minute ago"),
        (119, "1 minute ago"),
        (120, "2 minutes ago"),
    ] {
        assert_eq!(request(age).age_label(), label, "{age}");
    }
}

#[test]
fn a_single_scope_selection_round_trips() {
    let only_blog = grants(&[
        (READ, Scope::Only([app("app-blog")].into())),
        (DEPLOY, Scope::Only([app("app-blog")].into())),
        (MANAGE, Scope::All),
    ]);
    let selection = GrantSelection::from(&only_blog);
    assert!(!selection.everywhere && !selection.mixed);
    assert_eq!(selection.applications, [app("app-blog")].into());
    assert_eq!(selection.grants(), only_blog);
    assert!(GrantSelection::from(&grants(&[(MANAGE, Scope::All)])).everywhere);
}

#[test]
fn mixed_scopes_are_flagged_and_replaced_by_their_union() {
    let mixed = grants(&[
        (READ, Scope::Only([app("app-blog")].into())),
        (DEPLOY, Scope::Only([app("app-shop")].into())),
    ]);
    let selection = GrantSelection::from(&mixed);
    assert!(selection.mixed && !selection.everywhere);
    let both = Scope::Only([app("app-blog"), app("app-shop")].into());
    assert_eq!(
        selection.grants(),
        grants(&[(READ, both.clone()), (DEPLOY, both)])
    );
}

#[test]
fn no_chosen_application_keeps_only_installation_wide_permissions() {
    let selection = GrantSelection {
        permissions: [READ, MANAGE].into(),
        everywhere: false,
        applications: BTreeSet::new(),
        mixed: false,
    };
    assert_eq!(selection.grants(), grants(&[(MANAGE, Scope::All)]));
}

#[test]
fn token_form_validates_lifetime_before_tailnet() {
    let form = |days: &str, tailnet: &str| {
        TokenForm {
            name: "ci".into(),
            days: days.into(),
            tailnet: tailnet.into(),
        }
        .command(Grants::default())
    };
    let Ok(Manage::CreateToken { days, tailnet, .. }) = form("", "  tag:ci ") else {
        panic!("blank lifetime and a padded tag are valid");
    };
    assert_eq!(
        (days, tailnet),
        (
            None,
            Some(TailnetBinding::parse("tag:ci").expect("the tailnet binding parses"))
        )
    );
    let days_error = "Enter a positive number of days, or leave blank";
    assert_eq!(
        form("-1", "not a binding").expect_err("the binding is invalid"),
        days_error
    );
    assert_eq!(
        form("1.5", "").expect_err("the days are invalid"),
        days_error
    );
    assert_eq!(form("0", "").expect_err("the days are invalid"), days_error);
    form("30", "not a binding").expect_err("`form` should be rejected");
    let Ok(Manage::CreateToken { days, .. }) = form("30", "") else {
        panic!("a positive lifetime is valid");
    };
    assert_eq!(days, Some(30));
}

#[test]
fn agent_form_requires_a_lifetime_and_refuses_permissions_agents_never_hold() {
    let form = |days: &str, grants: Grants| {
        TokenForm {
            name: "claude".into(),
            days: days.into(),
            tailnet: String::new(),
        }
        .agent_command(grants)
    };
    let days_error = "Enter a positive number of days";
    assert_eq!(
        form("", Grants::default()).expect_err("the lifetime is blank"),
        days_error
    );
    assert_eq!(
        form("0", Grants::default()).expect_err("the lifetime is zero"),
        days_error
    );
    let mut admin = Grants::default();
    admin.grant_within(Permission::Admin, &Scope::All);
    assert_eq!(
        form("30", admin).expect_err("agents never hold admin"),
        "agents cannot hold `admin`"
    );
    let Ok(Manage::CreateAgent { days, .. }) = form("30", Grants::default()) else {
        panic!("a positive lifetime and no grants are valid");
    };
    assert_eq!(days, 30);
}

#[test]
fn an_expired_agent_reads_as_expired_even_while_paused() {
    let agent = |expires_at, paused| CredentialView {
        grants: None,
        id: "agent".into(),
        user_id: "alice".into(),
        kind: "agent".into(),
        name: "claude".into(),
        last_used_at: 0,
        expires_at,
        tailnet: None,
        paused,
        client_name: None,
        client_version: None,
        oauth_client: None,
    };
    assert_eq!(
        AgentStatus::at(&agent(Some(100), false), 50),
        AgentStatus::Active
    );
    assert_eq!(
        AgentStatus::at(&agent(Some(100), true), 50),
        AgentStatus::Paused
    );
    assert_eq!(
        AgentStatus::at(&agent(Some(100), true), 100),
        AgentStatus::Expired
    );
}

#[test]
fn agent_client_presets_produce_expected_setup_snippets() {
    let endpoint = "https://mcp.piqueld.example/api/v1/mcp";
    let claude_web = AgentClient::ClaudeWeb.connect(endpoint);
    assert_eq!(claude_web.snippet, endpoint);
    assert!(claude_web.needs_public_url);
    assert_eq!(
        claude_web.external.map(|action| action.url),
        Some("https://claude.ai/settings/connectors")
    );

    let chatgpt = AgentClient::ChatGpt.connect(endpoint);
    assert_eq!(chatgpt.snippet, endpoint);
    assert!(chatgpt.needs_public_url);
    assert_eq!(
        chatgpt.external.map(|action| action.url),
        Some("https://chatgpt.com/plugins")
    );

    let claude_code = AgentClient::ClaudeCode.connect(endpoint);
    assert_eq!(
        claude_code.snippet,
        "claude mcp add --transport http piqueld https://mcp.piqueld.example/api/v1/mcp"
    );
    assert!(!claude_code.needs_public_url);

    let codex = AgentClient::Codex.connect(endpoint);
    assert_eq!(
        codex.snippet,
        "codex mcp add piqueld --url https://mcp.piqueld.example/api/v1/mcp\ncodex mcp login piqueld"
    );

    let other = AgentClient::SomewhereElse.connect(endpoint);
    assert_eq!(other.snippet, endpoint);
    assert!(other.external.is_none());

    let setup = McpSetup {
        origin: "https://piqueld.example",
        token: "pqd_secret",
    };
    let parsed: serde_json::Value =
        serde_json::from_str(&setup.generic_json()).expect("valid JSON config");
    assert_eq!(
        parsed["mcpServers"]["piqueld"]["url"],
        "https://piqueld.example/api/v1/mcp"
    );
    assert_eq!(
        parsed["mcpServers"]["piqueld"]["headers"]["Authorization"],
        "Bearer pqd_secret"
    );
}

#[test]
fn onboarding_initial_step_and_tailnet_switch_url() {
    use piqueld_client::setup::Addresses;
    use piqueld_client::system::{DnsProviders, TailnetStatus};

    let mut status = SetupStatus {
        addresses: Addresses {
            public_url: "http://localhost:7845".into(),
            ..Addresses::default()
        },
        tailnet: TailnetStatus::default(),
        dns_providers: DnsProviders {
            pinned: false,
            accounts: Vec::new(),
        },
    };
    assert_eq!(
        OnboardingStep::initial(&status, false),
        OnboardingStep::Tailscale
    );
    assert_eq!(
        OnboardingStep::initial(&status, true),
        OnboardingStep::Account
    );
    assert_eq!(OnboardingStep::tailnet_switch_url(&status), None);

    status.tailnet.enabled = true;
    status.tailnet.healthy = true;
    status.tailnet.state = BackendState::Running;
    status.tailnet.url = Some("https://piqueld.tail.ts.net".into());
    assert_eq!(
        OnboardingStep::tailnet_switch_url(&status),
        Some("https://piqueld.tail.ts.net")
    );
    assert!(!OnboardingStep::tailnet_is_current(&status));
    assert_eq!(OnboardingStep::localhost_switch_url(&status), None);

    status.addresses.public_url = "https://piqueld.tail.ts.net".into();
    assert!(OnboardingStep::tailnet_is_current(&status));
    assert_eq!(OnboardingStep::tailnet_switch_url(&status), None);
    assert_eq!(
        OnboardingStep::localhost_switch_url(&status),
        Some(piqueld_client::setup::DEFAULT_PUBLIC_URL)
    );

    status.addresses.public_url_source = SettingSource::Configured;
    assert_eq!(OnboardingStep::tailnet_switch_url(&status), None);
    assert_eq!(OnboardingStep::localhost_switch_url(&status), None);
    status.tailnet.source = SettingSource::Configured;
    status.dns_providers.pinned = true;
    assert_eq!(
        OnboardingStep::initial(&status, false),
        OnboardingStep::Account
    );

    assert_eq!(
        OnboardingStep::account_redirect_url(
            "https://piqueld.tail.ts.net/dashboard/auth#invite=abc"
        ),
        "https://piqueld.tail.ts.net/dashboard/auth?step=account#invite=abc"
    );
    assert_eq!(
        OnboardingStep::from_query("?step=account"),
        Some(OnboardingStep::Account)
    );
    assert_eq!(OnboardingStep::from_query("?other=1"), None);
}
