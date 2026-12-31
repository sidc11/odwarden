#!/usr/bin/env bash
# Runs in a clean container, see test.sh: install, set up, block a bad commit,
# allow the repaired one, and remove everything again.
set -euo pipefail
wheel="$1"
fail() { echo "FAILED: $*" >&2 && exit 1; }
expect() { # expect <exit code> <text> <command...>
  local code="$1" text="$2" out status=0
  shift 2
  out="$("$@" 2>&1)" || status=$?
  [[ $status == "$code" && $out == *"$text"* ]] || fail "$* gave $status: $out"
}

export HOME=/tmp/home
mkdir -p "$HOME"
if command -v uv >/dev/null; then uv tool install -q --offline "$wheel"
else python3.9 -m pip install -q --user --no-index "$wheel"; fi
export PATH="$HOME/.local/bin:$PATH"
! command -v cargo >/dev/null || fail "this environment has Rust"
expect 0 "odwarden " odwarden --version
odwarden rules license | grep -q "GNU LESSER" || fail "the licence of the rules"

# A tiny copy of the structure of Odoo, next to the repository.
mkdir -p "$HOME/odoo/odoo/addons/base/models" "$HOME/shop_addons/shop"
echo "version_info = (20, 0, 0, FINAL, 0, '')" >"$HOME/odoo/odoo/release.py"
echo "{'name': 'Base'}" >"$HOME/odoo/odoo/addons/base/__manifest__.py"
printf 'class P(models.Model):\n    _name = "res.partner"\n    name = fields.Char()\n' \
  >"$HOME/odoo/odoo/addons/base/models/partner.py"
cd "$HOME/shop_addons"
git init -q .
git config user.name Test && git config user.email test@example.com
echo "{'name': 'Shop', 'version': '20.0.1.0.0', 'depends': ['base']}" >shop/__manifest__.py
echo "from . import partner" >shop/__init__.py

expect 1 "Nothing was changed" odwarden init
expect 0 "Done." odwarden init --yes
state() { find . "$HOME/.config" -type f -not -path './.git/objects/*' -printf '%p %T@ ' -exec md5sum {} \; | sort; }
before="$(state)"
expect 0 "Everything is set up already" odwarden init --yes
[[ $(state) == "$before" ]] || fail "the second init changed something"
expect 1 "install Claude Code" odwarden doctor

bad='class P(models.Model):\n    _inherit = "res.partnr"\n'
printf "$bad" >shop/partner.py
git add .
expect 1 "Did you mean \`res.partner\`" git commit -qm bad
sed -i 's/partnr/partner/' shop/partner.py
git add shop
expect 0 "OdWarden: passed" git commit -m good
printf 'print "x"\n' >shop/partner.py
git add shop
expect 1 "syntax" git commit -qm bad
expect 0 "no longer checked" odwarden uninstall --yes
[[ ! -e .git/hooks/pre-commit && ! -e .claude && ! -e AGENTS.md ]] || fail "something is left"
