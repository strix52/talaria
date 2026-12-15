# Security Policy

## Supported versions

Talaria has no releases yet. Security fixes land on `main`. Once releases
exist, only the latest release receives fixes.

## Reporting a vulnerability

Do not open a public issue, discussion or pull request for a security problem.

Report it privately through GitHub:
[Report a vulnerability](https://github.com/strix52/talaria/security/advisories/new)

Include:

- The Windows version and the Talaria version or commit
- Steps to reproduce, or a proof of concept
- The impact you expect (code execution, data exposure, privilege escalation, etc.)

## What to expect

- Acknowledgement within 7 days
- A fix or mitigation plan once the report is confirmed
- Credit in the published advisory, unless you prefer to stay anonymous

## Scope

In scope:

- The Talaria Windows app and its Rust core
- Local data handling: the index, notes and config files
- Release artifacts and the Windows installer, once published

Out of scope:

- Attacks that need an already compromised user account
- Vulnerabilities in third-party dependencies with no demonstrated impact on
  Talaria; report those upstream
