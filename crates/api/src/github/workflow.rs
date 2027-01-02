//! The GitHub Actions workflow that deploys an app.

/// What a project's `pubspec.yaml` says it needs, as `dod deploy` sees it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Dart,
    DartFrog,
    Flutter,
    /// No `pubspec.yaml`: a folder of files.
    Files,
}

impl Kind {
    pub fn of(pubspec: Option<&str>) -> Kind {
        let Some(text) = pubspec else { return Kind::Files };
        let has = |want: &str| text.lines().any(|l| l.split('#').next().unwrap_or_default().trim() == want);
        if has("sdk: flutter") {
            Kind::Flutter
        } else if text.lines().any(|l| l.trim_start().starts_with("dart_frog:")) {
            Kind::DartFrog
        } else {
            Kind::Dart
        }
    }
}

pub struct Workflow<'a> {
    /// The app's id.
    pub app: &'a str,
    pub label: &'a str,
    /// This service's address.
    pub api: &'a str,
    pub branch: &'a str,
    pub path: &'a str,
    /// What to run there first; empty: nothing.
    pub build: &'a str,
    pub previews: bool,
    pub kind: Kind,
    /// The Dart version of the nodes, if they said.
    pub dart: Option<&'a str>,
}

/// Where it goes. By the app's id, which stays: one repository can have
/// several apps.
pub fn file(app: &str) -> String {
    format!(".github/workflows/deploy-{app}.yml")
}

const PREVIEWS_ON: &str = "  pull_request:
    types: [opened, reopened, synchronize, closed]
";
const PREVIEWS_MAY: &str = "  pull-requests: write # for the comment with a preview's address
";
const PREVIEWS_IF: &str = "    # Pull requests from forks and from Dependabot can't prove who they are.
    if: >-
      github.event_name != 'pull_request' ||
      (github.event.pull_request.head.repo.full_name == github.repository && github.actor != 'dependabot[bot]')
";

/// The step that builds the project, in its folder.
fn build_step(build: &str, path: &str, previews: bool) -> String {
    if build.is_empty() {
        return String::new();
    }
    let mut step = String::from("      - name: Build\n");
    if previews {
        step += "        if: github.event.action != 'closed' # that only deletes the preview\n";
    }
    if !path.is_empty() {
        step += &format!("        working-directory: \"{path}\"\n");
    }
    step += "        run: |\n";
    for line in build.lines() {
        // An empty line stays empty
        step += &if line.is_empty() { "\n".to_string() } else { format!("          {line}\n") };
    }
    step
}

impl Workflow<'_> {
    /// Everything in it is checked before (names, the branch, the folder, the
    /// build command), so nothing has to be escaped.
    pub fn text(&self) -> String {
        let Workflow { app, label, api, branch, path, build, previews, kind, dart } = self;
        let when = |on: bool, text: &'static str| if on { text } else { "" };
        let dart_sdk = format!(
            "      - uses: dart-lang/setup-dart@v1\n{}",
            dart.map(|v| format!("        with:\n          sdk: \"{v}\" # what the server's nodes run\n")).unwrap_or_default()
        );
        let tools = match kind {
            Kind::Dart => dart_sdk,
            Kind::DartFrog => format!("{dart_sdk}      - run: dart pub global activate dart_frog_cli\n"),
            Kind::Flutter => "      - uses: subosito/flutter-action@v2\n        with:\n          channel: stable\n".into(),
            Kind::Files if build.is_empty() => "      # If the site has to be built, do that here.\n".into(),
            Kind::Files => String::new(),
        };
        let build = build_step(build, path, *previews);
        let path = if path.is_empty() { String::new() } else { format!("          path: \"{path}\"\n") };
        format!(
            r#"# Deploys {label} to Dart on Demand at {api}.
#
# There's no secret to set: the app is connected to this repository there, and
# each run gets a token of its own that ends after an hour.
name: Deploy {label}

on:
  push:
    branches: ["{branch}"]
{on}  workflow_dispatch:

concurrency:
  group: deploy-{app}-${{{{ github.event.pull_request.number || github.ref }}}}

permissions:
  contents: read
  id-token: write # proves to the server which repository this is
{may}
jobs:
  deploy:
{only}    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
{tools}{build}      - uses: ishafiul/dart_on_demand/action@main
        with:
          api: "{api}"
          name: "{app}"
{path}"#,
            on = when(*previews, PREVIEWS_ON),
            may = when(*previews, PREVIEWS_MAY),
            only = when(*previews, PREVIEWS_IF),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_a_project_by_its_pubspec() {
        assert_eq!(Kind::of(None), Kind::Files);
        assert_eq!(Kind::of(Some("name: shop\ndependencies:\n  shelf: ^1.4.0\n")), Kind::Dart);
        assert_eq!(Kind::of(Some("dependencies:\n  dart_frog: ^1.0.0\n")), Kind::DartFrog);
        assert_eq!(Kind::of(Some("dependencies:\n  flutter:\n    sdk: flutter # ui\n")), Kind::Flutter);
    }

    #[test]
    fn says_what_the_app_needs() {
        let all = Workflow {
            app: "shop-k3f9x2",
            label: "shop",
            api: "https://deploy.example.com",
            branch: "main",
            path: "server",
            build: "",
            previews: true,
            kind: Kind::Dart,
            dart: Some("3.14.1"),
        };
        let t = all.text();
        for want in [
            "branches: [\"main\"]", "types: [opened, reopened, synchronize, closed]", "id-token: write", "pull-requests: write",
            "group: deploy-shop-k3f9x2-${{ github.event.pull_request.number || github.ref }}", "sdk: \"3.14.1\"", "name: \"shop-k3f9x2\"",
            "path: \"server\"", "dependabot[bot]",
        ] {
            assert!(t.contains(want), "no {want} in:\n{t}");
        }
        assert!(!t.contains("secrets.") && !t.contains("run:"), "{t}");

        let t = Workflow { previews: false, path: "", kind: Kind::Files, ..all }.text();
        for not in ["pull_request:", "pull-requests", "setup-dart", "path:", "dependabot"] {
            assert!(!t.contains(not), "{not} in:\n{t}");
        }
        assert!(t.contains("# If the site has to be built"));
    }

    #[test]
    fn builds_before_it_deploys() {
        let all = Workflow {
            app: "shop-k3f9x2",
            label: "shop",
            api: "https://deploy.example.com",
            branch: "main",
            path: "apps/web",
            build: "npm ci # \"all\": {it}\n\nif true; then\n  npm run build\nfi",
            previews: true,
            kind: Kind::Files,
            dart: None,
        };
        let t = all.text();
        let step = r#"      - uses: actions/checkout@v4
      - name: Build
        if: github.event.action != 'closed' # that only deletes the preview
        working-directory: "apps/web"
        run: |
          npm ci # "all": {it}

          if true; then
            npm run build
          fi
      - uses: ishafiul/dart_on_demand/action@main
"#;
        assert!(t.contains(step), "{t}");
        let t = Workflow { path: "", previews: false, build: "make", kind: Kind::Dart, ..all }.text();
        assert!(t.contains("      - uses: dart-lang/setup-dart@v1\n      - name: Build\n        run: |\n          make\n      - uses: ishafiul"), "{t}");
    }
}
