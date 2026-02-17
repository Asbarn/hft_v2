# AWS Deployment - HFT Bybit Market Maker

## Infrastructure

| Resource | Value |
|----------|-------|
| **Region** | `ap-southeast-1` (Singapore) |
| **Availability Zone** | `ap-southeast-1a` (AZ ID: `apse1-az2`) |
| **Instance ID** | `i-062d9362b80b27eff` |
| **Instance Type** | `c7i-flex.large` (2 vCPU, 4GB RAM) |
| **AMI** | `ami-0eb42678783f21d53` (Amazon Linux 2023, kernel 6.12) |
| **Public IP** | `47.129.230.57` |
| **Key Pair** | `hft-singapore` (ED25519) |
| **Security Group** | `sg-0c9187903a9202d72` (`hft-sg`) - SSH only (port 22) |
| **Disk** | 30GB gp3 EBS |

## Why Singapore apse1-az2?

Bybit's matching engine runs on AWS Singapore in Availability Zones `apse1-az2` and `apse1-az3` (per [Bybit API FAQ](https://bybit-exchange.github.io/docs/faq)). Placing our server in the same AZ minimizes network hops.

## Latency Results

### EC2 Singapore (apse1-az2)

| Endpoint | Ping RTT | REST Total | TCP Connect | TLS Handshake |
|----------|----------|------------|-------------|---------------|
| api.bybit.com | 0.96ms | 16ms | 1.7ms | 8.6ms |
| api-demo.bybit.com | 0.97ms | 14ms | 1.7ms | 8.6ms |
| stream.bybit.com | 0.96ms | - | - | - |

### Local Machine (Windows, for comparison)

| Endpoint | REST Total | TCP Connect | TLS Handshake |
|----------|------------|-------------|---------------|
| api.bybit.com | 350ms | 65ms | 140ms |
| api-demo.bybit.com | 367ms | 61ms | 130ms |

**Improvement: ~22x faster REST round-trip (350ms -> 16ms)**

## SSH Access

```bash
ssh -i ~/.ssh/hft-singapore.pem ec2-user@47.129.230.57
```

## Deployed Files

```
~/hft_v2/
  target/release/hft_v2   # Release binary
  config.toml              # Trading config
  .env                     # API keys (BYBIT_API_KEY, BYBIT_API_SECRET)
  data/                    # Trade logs
  logs/                    # App logs
  state/                   # Persisted engine state
```

## Running the Bot (systemd)

### One-time setup

```bash
ssh -i ~/.ssh/hft-singapore.pem ec2-user@47.129.230.57
# Install the systemd unit file
sudo cp ~/hft_v2/deploy/hft-mm.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl enable hft-mm   # auto-start on boot
```

### Start / Stop / Restart

```bash
sudo systemctl start hft-mm
sudo systemctl stop hft-mm
sudo systemctl restart hft-mm
sudo systemctl status hft-mm
```

### Logs (via journald)

```bash
# Live tail:
journalctl -u hft-mm -f
# Last 100 lines:
journalctl -u hft-mm -n 100 --no-pager
# Filter for key events:
journalctl -u hft-mm --no-pager | grep -E 'STATS|Fill|LATENCY|Kill|ERROR'
```

The service auto-restarts on crash (5s delay, max 5 restarts per 60s burst window).

## Current Status

The bot is running (PID 34050). Observations from initial logs:
- Book data streaming at ~50 updates/sec (20ms intervals)
- Sell-side orders placing and filling successfully
- ~~Buy-side orders hitting `error decoding response body`~~ — **Fixed** in `fc42946` (two-phase response parsing). Needs redeploy.
- Position oscillating around -5 to +5 lots
- Realized P&L: +15 ticks so far
- IM rate: 2.59% (healthy, well below 70% reduce-limits threshold)

## Deploying Updates

### Prerequisites (one-time EC2 setup)

```bash
ssh -i ~/.ssh/hft-singapore.pem ec2-user@47.129.230.57

# Install Rust toolchain
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
source ~/.cargo/env

# Install build dependencies (Amazon Linux 2023)
sudo dnf install -y git gcc openssl-devel pkg-config
```

### Deploy

```bash
ssh -i ~/.ssh/hft-singapore.pem ec2-user@47.129.230.57
cd ~/hft_v2

# Pull latest code
git pull

# Build release binary
cargo build --release

# Reinstall service file (if changed) and restart
sudo cp deploy/hft-mm.service /etc/systemd/system/
sudo systemctl daemon-reload
sudo systemctl restart hft-mm

# Verify startup
sleep 2 && journalctl -u hft-mm -n 20 --no-pager
```

### Quick deploy one-liner (from local machine)

```bash
ssh -i ~/.ssh/hft-singapore.pem ec2-user@47.129.230.57 \
  'cd ~/hft_v2 && git pull && cargo build --release && sudo cp deploy/hft-mm.service /etc/systemd/system/ && sudo systemctl daemon-reload && sudo systemctl restart hft-mm && sleep 2 && journalctl -u hft-mm -n 20 --no-pager'
```

## Notes

- **IP is ephemeral** - will change if instance is stopped/started. Attach an Elastic IP for persistence.
- **Free-tier instance** - account is restricted to free-tier types. Upgrade to `c7i.xlarge` for production when restrictions lift.
- **Rotate AWS access key** - credentials were exposed during setup.
- **Security group** allows SSH from `0.0.0.0/0` - restrict to your IP for production.
