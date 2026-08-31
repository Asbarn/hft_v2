# AWS Deployment — Bybit Market Maker

Reference notes for running the engine on a co-located AWS instance. Concrete account
identifiers (instance/AMI/security-group IDs, public IP, key-pair name) are intentionally
omitted — substitute your own.

## Infrastructure

| Resource | Value |
|----------|-------|
| **Region** | `ap-southeast-1` (Singapore) |
| **Availability Zone** | `ap-southeast-1a` (AZ ID: `apse1-az2`) |
| **Instance Type** | `c7i-flex.large` (2 vCPU, 4 GB RAM) |
| **OS** | Amazon Linux 2023 (kernel 6.12) |
| **Disk** | 30 GB gp3 EBS |
| **Security Group** | SSH only (port 22), restricted to a single source IP |

## Why Singapore `apse1-az2`?

Bybit's matching engine runs on AWS Singapore in availability zones `apse1-az2` and
`apse1-az3` (per the [Bybit API FAQ](https://bybit-exchange.github.io/docs/faq)). Placing the
engine in the same AZ minimises network hops. AZ *names* (`ap-southeast-1a`) are shuffled per
account — the AZ **ID** (`apse1-az2`) is the one that matters.

## Measured network latency

Measured 2026-02-17 from a `c7i-flex.large` in `apse1-az2`:

| Endpoint | Ping RTT | REST total | TCP connect | TLS handshake |
|----------|----------|------------|-------------|---------------|
| `api.bybit.com` | 0.96 ms | 16 ms | 1.7 ms | 8.6 ms |
| `api-demo.bybit.com` | 0.97 ms | 14 ms | 1.7 ms | 8.6 ms |
| `stream.bybit.com` | 0.96 ms | — | — | — |

For comparison, from a residential connection in Europe:

| Endpoint | REST total | TCP connect | TLS handshake |
|----------|------------|-------------|---------------|
| `api.bybit.com` | 350 ms | 65 ms | 140 ms |
| `api-demo.bybit.com` | 367 ms | 61 ms | 130 ms |

**~22× faster REST round-trip from the co-located instance (350 ms → 16 ms).**

## Deployed layout

```
~/hft_v2/
  target/release/hft_v2    # release binary
  config.toml              # trading config
  .env                     # BYBIT_API_KEY / BYBIT_API_SECRET (never committed)
  data/                    # trade logs
  logs/                    # app logs
  state/                   # persisted engine state (crash recovery)
```

## One-time EC2 setup

```bash
ssh -i ~/.ssh/<your-key>.pem ec2-user@<instance-ip>

# Rust toolchain
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
source ~/.cargo/env

# Build dependencies (Amazon Linux 2023)
sudo dnf install -y git gcc openssl-devel pkg-config

# systemd unit
sudo cp ~/hft_v2/deploy/hft-mm.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable hft-mm     # auto-start on boot
```

## Run / stop

```bash
sudo systemctl start hft-mm
sudo systemctl stop hft-mm
sudo systemctl restart hft-mm
sudo systemctl status hft-mm
```

The unit auto-restarts on crash (5 s delay, max 5 restarts per 60 s burst window). Combined
with Bybit DCP (disconnect-cancel-all) and the persisted state file, a restart re-attaches to
exchange state rather than starting blind — see `src/engine/recovery.rs`.

## Logs (journald)

```bash
journalctl -u hft-mm -f                    # live tail
journalctl -u hft-mm -n 100 --no-pager     # last 100 lines
journalctl -u hft-mm --no-pager | grep -E 'STATS|Fill|LATENCY|Kill|ERROR'
```

## Deploying an update

```bash
ssh -i ~/.ssh/<your-key>.pem ec2-user@<instance-ip>
cd ~/hft_v2
git pull
cargo build --release
sudo cp deploy/hft-mm.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl restart hft-mm
sleep 2 && journalctl -u hft-mm -n 20 --no-pager
```

## Observed run — 2026-02-17, Bybit **Demo Trading**

Recorded while the engine was quoting `1000PEPEUSDT` on Bybit's demo-trading endpoints
(`api-demo.bybit.com`) against **live mainnet market data**, at ~$5.77 notional per side:

- book data streaming at ~50 updates/sec (20 ms intervals)
- sell-side orders placing and filling; buy side initially failed on `error decoding response
  body`, fixed by two-phase response parsing (see `src/execution/rest_client.rs`)
- position oscillating between −5 and +5 lots
- realized P&L **+15 ticks** (1 tick = `tick_size × lot_size` = $0.0001, so ≈ $0.0015 — a
  functional signal that the loop closes round trips, **not** a profitability result)
- initial-margin rate 2.59%, well below the 70% reduce-limits threshold

Mainnet endpoints and larger sizing were wired up in the final commit; see
[Project status](README.md#project-status) for what was and was not run with real capital.

## Operational notes

- **Elastic IP** — a stopped/started instance gets a new public IP; attach an EIP if you need
  a stable address.
- **Instance sizing** — `c7i-flex.large` is burstable; a sustained hot path wants a
  non-flex instance (`c7i.xlarge` or better) with the strategy thread pinned to a core.
- **Security group** — never leave SSH open to `0.0.0.0/0`; restrict to a single source IP.
- **Credentials** — API keys live only in `.env` on the instance (gitignored). Use a key
  scoped to trading on one symbol, with withdrawals disabled and an IP allow-list.
