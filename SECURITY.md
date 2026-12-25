# Security

mu runs coding agents that can execute commands and edit files, so security problems matter here.

**Please don't report them in a public issue.** Use [Report a vulnerability](https://github.com/gajishere/mu-releases/security/advisories/new) instead; only the maintainer sees it. Say what an attacker could do, the steps, and your mu version.

Most useful are ways around what mu promises:

- a command, file edit or desktop action that runs without the approval it should have needed
- changing protected files with an agent that mu guards, while Bypass is off
- controlling mu through the phone link, the local bridge or a web page without being paired or allowed

Which agents ask, and for what, is in the [guide](docs/guide.md#who-asks-for-what). Codex, Gemini CLI and Grok follow their own limits; a way around those belongs with their makers.

With **Bypass** on, agents may run anything without asking. That is what the setting does, not a vulnerability.

Fixes go into the newest version only.
