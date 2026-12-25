# Security

## Reporting a problem

Please don't open a public issue. On GitHub, open this repository's **Security** tab and choose **Report a vulnerability**: only the maintainers see it. If that button isn't there, open an issue that asks for a private contact and says nothing about the problem.

It helps to say which version you run, what someone needs to use the problem (an account, a deployed app, nothing at all), what they gain, and the steps to repeat it. Try it on your own server only, never on someone else's.

What to expect:

- This is a small project without a support team, so answers have no guaranteed time. You should hear back within a week.
- We confirm the problem with you, fix it in private, release the fix, and then publish an advisory. It names you if you want that.
- There is no bug bounty.

## Supported versions

Only the [latest release](https://github.com/ishafiul/dart_on_demand/releases/latest) gets security fixes. Update from the console's Fleet page or by running the installer again ([how](docs/install.md)).

## What counts

Apps run other people's code, so these matter most:

- An app that gets out of its sandbox: reads another app's files, secrets, stored data or traffic, or controls the node.
- Ways around sign-in, a role or a token's scopes; reaching another team's apps.
- Secrets that show up in logs, in an answer or in the bucket unencrypted.
- A visitor who can stop the node, or an app that isn't theirs, with a few requests.
- An update or install that runs something other than an official release.

## What the sandbox promises, and what it doesn't

On a Linux server installed with `install.sh`, each app runs in its own bubblewrap sandbox with a seccomp filter, and memory, CPU and process limits by cgroup. It can't see other apps' files, secrets or sockets, run programs, or reach this server's own services and the cloud's metadata address. [Isolation and limits](docs/isolation.md) describes it in detail.

It is meant for apps from people you gave an account to. **It isn't made to run code from strangers:**

- All apps share the server's kernel, and run native code through `dart:ffi`. A hole in the kernel can break the sandbox.
- All apps run as the same Linux user.
- Apps with `network = true` can reach the internet and other machines on the server's private network.
- An app's settings may raise its own limits. Disk space and bandwidth aren't limited.
- Without a sandbox (`--no-sandbox`, or a node started by hand without bubblewrap) nothing keeps apps apart. The sandbox on macOS is for development.

These are known limits, not vulnerabilities, though ideas for them are welcome as normal issues. Server admins are trusted: they can read every app's data.
