# Security policy

Asobia is pre-release software. Even so, it touches things people care about (save files, game launching, local files), so we take security reports seriously.

## Reporting a problem

Please report it **privately**, not in a public issue or a pull request:

1. Open the **Security** tab of this repository on GitHub.
2. Choose **Report a vulnerability** (a private security advisory).
3. Describe what you found, how to reproduce it, and what you think the impact is.

Any language is fine. If the "Report a vulnerability" button is not there, open a normal issue that says only "I have a security report, please enable private reporting", with no details, and we will set up a private channel.

## What is useful to include

- the version or commit, and your Windows version;
- steps to reproduce, and what you expected to happen instead;
- whether it can lose or expose saves, run code, or reach outside the folders Asobia should stay in.

## What to expect

This is a small volunteer project. We will try to confirm a report within a week and tell you what we plan to do. There is no bug bounty. If you want to be credited in the fix, say so, and say how.

## Scope

In scope: the daemon, the window, the command line, the save engine and its file formats, the local channel between the window and the daemon, and the plugin host.

Out of scope: problems in Steam or other store clients, in games, or in Qt itself (report those to their owners). Attacks that need an attacker who already controls your user account are usually out of scope too.

## Supported versions

There is no release yet. Fixes go to the `main` branch.
