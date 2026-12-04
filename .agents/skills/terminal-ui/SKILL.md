---
name: terminal-ui
description: Build and verify CHETOR's approved purple terminal installation wizard and keyboard-driven interface.
---

# CHETOR Terminal Interface

Preserve the owner-approved visual identity:

- Purple accents.
- Minimalist terminal presentation.
- Bordered panels.
- Consistent header and footer.
- Arrow-key navigation.
- Enter to select.
- Back and cancellation.
- Clear progress and error messages.

Welcome menu:
- Install CHETOR
- Update existing installation
- System diagnostics
- Uninstall
- Exit

Keep presentation separate from operational logic.
Use existing installer function contracts.
Never fabricate progress or success.
Show unsupported operations as unavailable.
Restore terminal state after interrupts and errors.
Support SSH terminals and plain-text fallback.
Avoid mandatory external TUI dependencies.

Verify navigation, cancellation, input validation,
small terminal sizes and terminal-state restoration.
