#!/usr/bin/env bash
# Scenario 3: rising event lag. serve runs in a user systemd scope (p72-serve-s3); under the bots'
# load (8 bots, 7 min, seed 7303) its CPU quota drops to S3_QUOTA (default 5%) at +2:00 for 120 s, then is lifted.
# Needs a user systemd with the cpu controller delegated (XDG_RUNTIME_DIR set). Undo: universe.sh down s3.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}"
. "$here/env.sh"
mark() { echo "$(p72_now) $*" | tee -a "$P72_LOGS/timeline.txt"; }
P72_WRAP="systemd-run --user --scope --unit=p72-serve-s3 --quiet" "$here/universe.sh" up s3 > /dev/null
"$here/universe.sh" load s3 7 7303 &
load=$!
sleep 120
mark "FAULT: CPUQuota=${S3_QUOTA:-5%} on p72-serve-s3"
systemctl --user set-property --runtime p72-serve-s3.scope CPUQuota=${S3_QUOTA:-5%}
sleep 120
systemctl --user set-property --runtime p72-serve-s3.scope CPUQuota=
mark "CLEAR: CPUQuota lifted"
wait "$load" || mark "bots exited non-zero"
"$here/universe.sh" down s3 > /dev/null
