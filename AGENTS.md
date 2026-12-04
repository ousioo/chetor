
<!-- BEGIN CHETOR ENGINEERING POLICY -->

# CHETOR Engineering Policy

## Execution

- Prefer completed functionality over planning and progress reports.
- For implementation assignments, make actual source changes.
- Fix correctable defects within the approved scope.
- Continue independent work when external verification is blocked.
- Never substitute documentation for requested implementation.
- Avoid unnecessary refactoring and task subdivisions.
- Do not repeat successful tests without a relevant reason.
- Use one final regression run per assignment.

## Verification

- Distinguish implemented, fixture-verified and live-verified.
- Use isolated fixtures when live infrastructure is unavailable.
- Never claim verification that was not performed.
- Never bypass sandbox restrictions.
- Keep unverified consequential execution paths gated.

## Safety

- Preserve existing services and persistent data.
- Prefer rootless Podman.
- Never change host networking, DNS, Nginx or firewall rules without approval.
- Never expose credentials in logs or reports.
- Browser authentication uses username/password.
- No unauthorized commits, pushes, releases or deployments.

## Reporting

Report actual changes, verification results and remaining blockers.
Keep reports concise.

<!-- END CHETOR ENGINEERING POLICY -->
