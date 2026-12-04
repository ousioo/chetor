# Alpha.18 acceptance findings

Sanitized record preserved outside disposable acceptance storage before Alpha.20 preparation.

- Isolated image build and combined daemon startup passed.
- Memory, CPU, and PID limits enforced: 1 GiB, 2 CPUs, 256 PIDs.
- Observed usage: 113.3 MB memory, 19.76% CPU, 91 PIDs.
- Four default-worker SOCKS, DNSPort, and adapter pairs initialized.
- Three raw Tor workers forwarded HTTPS successfully.
- Snowflake secure DNS adapter forwarded HTTPS successfully.
- DNS deadline and worker eligibility issues were investigated and corrected in C04.5.
- Controlled shutdown completed in 65 ms with exit code 0; no OOM occurred.
- Production services remained active.

This record contains no credentials, bridge values, or private runtime data.
