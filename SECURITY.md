# Security policy

## Reporting a vulnerability

**Please do not open a public issue.** Report it privately: on the repository's **Security** tab, choose **Report a vulnerability** ([direct link](https://github.com/NothingGaming12/Void-Editor/security/advisories/new)).

Include the version or commit, your OS, what you did, what happened, and a file that triggers it if you can share one. Remove anything personal from logs and project files first.

You should get a first reply within two weeks. This is a small spare-time project, so a fix may take longer; you will be told where it stands. Please give a reasonable time to fix a problem before publishing it.

## Supported versions

Only the latest release and `main` get fixes.

## What counts

Of most interest: crashes or code execution from opening a crafted media, `.void`, `.cube` or settings file; writing or deleting files outside the places the editor uses; command-line injection into `ffmpeg`, `curl` or `espeak-ng`; and anything sent over the network that the [privacy notes](docs/guide/privacy.md) do not describe.
