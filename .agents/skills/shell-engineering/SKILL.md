---
name: shell-engineering
description: Implement and verify safe Bash scripts, installer operations, proxy acquisition, container lifecycle and recovery.
---

# Shell Engineering

- Inspect existing function contracts before editing.
- Validate argument counts and input values.
- Quote expansions and use arrays for command arguments.
- Avoid eval and unsafe command construction.
- Check command exit statuses explicitly.
- Use private temporary directories and scoped cleanup.
- Never remove resources not owned by the current operation.
- Keep secrets out of external command arguments and logs.
- Do not silently bypass a selected proxy.
- Use bounded timeouts and retries.
- Preserve persistent data during updates and uninstall.
- Retain rollback information before consequential changes.
- Distinguish Manual, Immediate and Automatic startup.
- Reject unsupported runtime configurations explicitly.

Verification:
- Run bash -n.
- Run relevant installer fixture tests.
- Test failure and cancellation paths.
- Run ShellCheck if already installed.
- Run git diff --check.

Do not install additional testing tools without approval.
