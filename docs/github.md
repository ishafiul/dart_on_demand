# Deploy from GitHub

Connect an app to a GitHub repository, and every push to its branch deploys it. Pull requests get a [preview](previews.md) each. There's no token to make or store.

## Connect an app

In the console:

- **An app you have:** its **Settings**, under **GitHub**. It doesn't matter how it was deployed until now, and `dod deploy` keeps working.
- **A new one:** **Apps**, **Import from GitHub**.

Then:

1. **Continue with GitHub**, and choose which repositories the GitHub App may use, if you haven't yet.
2. Choose the repository, the branch, the project's folder if it isn't the whole repository, and whether pull requests get previews. If files have to be built first, give a [build command](#build-command) too.
3. **Open pull request**. It adds a GitHub Actions workflow, `.github/workflows/deploy-<app id>.yml`, made for your project: Dart, Dart Frog, Flutter or plain files. Read it, change what you like, and merge it. That push is the first deploy.

Every later push deploys by itself. The app's settings say when a run last came.

You have to be in the app's team, and your GitHub account has to be able to push to the repository. A repository can have several apps, each in a folder of its own.

## Build command

The workflow gets the repository as it is in git, and `dod deploy` compiles Dart and Flutter apps itself. What else has to be made first is for the **build command**: a front end, generated code, a folder that `.gitignore` leaves out. Without it, the deploy stops with `no such folder`, or misses those files.

| The project | Build command | In its `app.toml` |
|---|---|---|
| A front end that builds into `dist` | `npm ci && npm run build` | `assets = "dist"` |
| A Dart server that uses `build_runner` | `dart pub get && dart run build_runner build` | |
| A server in `server/`, and a script at the repository's top that makes `server/public` | `../web/build.sh` | `assets = "public"` |

- It runs in the project's folder, in Bash on Ubuntu, before each deploy. Several lines are fine, and the first command that fails stops the deploy.
- GitHub's machines have Node, Rust, Python, Docker and [much more](https://github.com/actions/runner-images). Dart or Flutter is installed before it runs, if the project uses it. Install anything else in the command, or add a step to the workflow by hand.
- A front end needs `assets` in `app.toml`, the folder its build makes. Without it, the whole project folder is the site, `node_modules` too.
- **To change it later:** the app's **Settings**, **GitHub**, **Change**, then **Open pull request** and merge it. Until then, the workflow in the repository has the old one.
- Only someone who can push to the repository can change it, signed in with GitHub: it runs there, with what the repository's workflows may use.
- Don't write secrets in it: it's in the workflow for everyone who can read the repository. Use [GitHub's secrets](https://docs.github.com/actions/security-guides/using-secrets-in-github-actions), like `${{ secrets.NPM_TOKEN }}`.

**A workflow you changed by hand** is replaced by that pull request, with the one the console makes. Check what it removes before you merge it, or leave the pull request and change the file yourself.

## Set it up on your server

Once, by an admin: the first time someone opens **GitHub** in an app's settings, or on the **Fleet** page, **Make GitHub App**. GitHub shows what it may do and asks you to confirm. It belongs to your account, or to an organization you name.

- The server needs a [domain or address GitHub can reach](install.md): deploys come from GitHub's machines. On `localhost` you can't open the pull request.
- The App may read and write the repositories it's given: contents, pull requests and workflows. The server uses that only to open the pull request with the workflow, with a token for that one repository.
- Its keys are kept encrypted, with the server's [master key](secrets.md).
- To remove it, use the **Fleet** page, then delete it on GitHub too. Apps stay live and connected, and deploy again once there's a new App with access to their repositories.

## How it works

The build runs in GitHub Actions, not on your server. When a run wants to deploy, GitHub signs a statement of which repository, branch and event it's for (OpenID Connect). The server checks it and gives the run a token for the connected app. The token ends after an hour, and there's nothing in it to leak or renew.

| The run is for | It can |
|---|---|
| a push to the connected branch, or the workflow started by hand or on a schedule there | deploy the app, and its previews |
| a pull request, or another branch | deploy and delete previews, not the app. They can't use the app's data (`share-data`) |
| the same with previews off | nothing |
| `pull_request_target`, `workflow_run`, `issue_comment` and other events | nothing: they can run on your branch for what a stranger sent |

Pull requests from forks and from Dependabot can't get a token, so the workflow skips them.

It stops when the App can't reach the repository any more, when the app is disconnected, and when whoever connected it leaves the team: then someone else connects it again. Each token given is in the [audit log](accounts.md).

**Anyone who can push to the connected branch can deploy the app.** Protect that branch on GitHub if that's more people than it should be.

## In a workflow of your own

Leave out `token`, and give the job `id-token: write`:

```yaml
permissions:
  contents: read
  id-token: write # proves to the server which repository this is
  pull-requests: write # for the comment with a preview's address

jobs:
  deploy:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - uses: dart-lang/setup-dart@v1
      - uses: ishafiul/dart_on_demand/action@main
        with:
          api: https://deploy.example.com
          name: shop-k3f9x2 # the app's id; only needed when the repository has several
```

Its other settings are in [previews](previews.md#a-preview-for-every-pull-request). `api` has to be the address the server knows itself by, the one in the console.

## When it doesn't work

- **"no such folder"**: a build makes that folder, and git doesn't have it. Set a [build command](#build-command).
- **"no app here is connected to ..."**: connect the repository in the app's settings. After moving the code to a new repository, connect that one.
- **"the GitHub App can't reach ..."**: give the App that repository: **Choose more on GitHub**, in the list of repositories.
- **"this run can only deploy previews"**: the run isn't for the connected branch. Change the branch in the app's settings, then **Update pull request**, so the workflow has it too.
- **"there's no token"**: the job has no `id-token: write`, or it's for a fork's pull request.

Without the GitHub App, [a token in a secret](previews.md#a-preview-for-every-pull-request) works as before, also in other CI.
