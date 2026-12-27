#!/usr/bin/env bash
# The .deb for Ubuntu also installs on Debian 13.
set -euo pipefail
exec "$(dirname "$0")/package-linux-release.sh" ubuntu
