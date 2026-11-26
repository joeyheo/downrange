#!/usr/bin/env bash
# Look through every commit for things that shouldn't become public: keys, tokens, passwords,
# private paths and large binaries. Prints what it finds; exits 1 if anything looks like a secret.
# A clean result isn't proof. Read the output and skim `git log --stat` yourself.
set -u
cd "$(dirname "$0")/.."
found=0
patterns='(ghp_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}|gho_[A-Za-z0-9]{20,}|AKIA[0-9A-Z]{16}|sk-[A-Za-z0-9]{20,}|xox[abp]-[A-Za-z0-9-]{10,}|-----BEGIN [A-Z ]*PRIVATE KEY-----|AIza[0-9A-Za-z_-]{30,}|(password|passwd|secret|api_key|apikey|token)[[:space:]]*[:=][[:space:]]*["'"'"'][^"'"'"'[:space:]]{8,})'
echo "== possible secrets in any commit"
if git log --all -p --no-color | grep -nE "^\+.*$patterns" | grep -v "history-scan.sh" | head -50 | tee /tmp/history-scan.txt | grep -q .; then
  cat /tmp/history-scan.txt
  found=1
else
  echo "none"
fi
echo "== files over 5 MB ever committed"
git rev-list --objects --all | git cat-file --batch-check='%(objecttype) %(objectname) %(objectsize) %(rest)' \
  | awk '$1=="blob" && $3>5000000 {printf "%.1f MB  %s\n", $3/1e6, $4}' | sort -rn | head -20
echo "== email addresses in commit authors"
git log --all --format='%an <%ae>' | sort -u
exit $found
