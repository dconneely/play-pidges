#!/bin/sh
# doc-kit-check - verify a repository against the doc-kit specification (docs/spec.md in the kit).
#
# Usage:  sh path/to/doc-kit-check.sh [check ...]
#         with no arguments, runs every check
#
# Checks: map    §2.2-2.7  the map is complete and consistent
#         adr    §3.1-3.4  records are numbered, statused and structured; notes are numbered
#         plan   §3.3      the plan has not become a graveyard, nor kept the template's example
#
# Exits 0 if clean, 1 if anything failed. Run it by hand: nothing in this kit
# requires it, and a repository that holds these properties without ever
# running it is conformant (docs/spec.md §6).
#
# On Windows use `sh`, not `bash` - the `bash` on PATH is usually WSL's, which
# sees a different filesystem and will report every file missing.
#
# Gitignored files, and files marked linguist-vendored or linguist-generated, are
# not documentation files (§1). Telling them needs `git`; without it, they are
# checked like any other file.

set -eu

# Locale-independent collation: string comparison and sort order must not vary by runner.
LC_ALL=C
export LC_ALL

MAP=DOC-MAP.md
NL='
'
TAB='	'

failures=0
warnings=0
current=''

group() { current=$1; }
fail() {
	failures=$((failures + 1))
	printf '%s\n' "FAIL [$current] $1" >&2
	[ $# -gt 1 ] && printf '       %s\n' "$2" >&2
	return 0
}
warn() {
	warnings=$((warnings + 1))
	printf '%s\n' "WARN [$current] $1" >&2
	[ $# -gt 1 ] && printf '       %s\n' "$2" >&2
	return 0
}

# Asked once: on Windows each process costs tens of milliseconds, and the checks run in loops.
if command -v git >/dev/null 2>&1 && git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
	git_ok=0
else
	git_ok=1
fi
has_git() { return "$git_ok"; }

# within LIST ITEM - true when ITEM is a whole line of the newline-separated LIST. A case
# pattern, not grep, so a loop over files starts no process.
within() {
	case "$NL$1$NL" in *"$NL$2$NL"*) return 0 ;; esac
	return 1
}

# Filter stdin (one path per line) to the ones git excludes from documentation (§1): gitignored,
# or with linguist-vendored or linguist-generated set. Prints nothing without git.
exempt_of() {
	ex_in=$(cat)
	{ has_git && [ -n "$ex_in" ]; } || return 0
	printf '%s\n' "$ex_in" | git -c core.quotePath=false check-ignore --stdin || true
	printf '%s\n' "$ex_in" |
		git -c core.quotePath=false check-attr --stdin linguist-vendored linguist-generated |
		sed -n -e 's/: linguist-vendored: set$//p' -e 's/: linguist-vendored: true$//p' \
			-e 's/: linguist-generated: set$//p' -e 's/: linguist-generated: true$//p'
}

# not_templates - drop templates/ paths from stdin, but only in a repository distributing the kit,
# which has templates/DOC-MAP.md (§2.8). Elsewhere a templates/ directory is documentation.
not_templates() {
	if [ -f templates/DOC-MAP.md ]; then grep -v '^templates/' || true; else cat; fi
}

# doc_files - the documentation files (§1), one per line, sorted: Markdown files outside the
# conventional archive (its own README.md excepted), the kit's templates, top-level dot-directories
# (other than Copilot's agent instruction files) and licence files, less those git exempts. An archive elsewhere is covered by its map entry.
doc_files() {
	set +f
	df_all=$(find . -name '*.md' ! -path './.git/*' \
		\( ! -path './docs/archive/*' -o -path './docs/archive/README.md' \) | sed 's:^\./::' |
		not_templates |
		awk '!/^\.[^\/]*\// || /^\.github\/copilot-instructions\.md$/ ||
			/^\.github\/instructions\/.*\.instructions\.md$/' |
		{ grep -v -E '(^|/)(LICEN[CS]E|COPYING)[^/]*$' || true; } | sort)
	df_skip=$(printf '%s' "$df_all" | exempt_of)
	set -f
	df_ifs=$IFS
	IFS=$NL
	for df_f in $df_all; do
		within "$df_skip" "$df_f" || printf '%s\n' "$df_f"
	done
	IFS=$df_ifs
	set +f
}

# section FILE HEADING - the lines under a "## Heading" up to the next "## "
section() {
	awk -v h="$2" '{ sub(/\r$/, "") } $0 == h { f = 1; next } /^## / && f { exit } f' "$1"
}

# First backticked cell of each table row: the artefact's path.
# shellcheck disable=SC2016  # the backticks are literal Markdown, not command substitution
table_paths() {
	section "$MAP" "$1" | sed -n 's/^| `\([^`]*\)`.*/\1/p'
}

# The layout block is an indented tree; rebuild full paths with a prefix stack
# keyed on indentation. Only a bare `name/` line is a container. A directory
# followed by description text is a leaf: one artefact, matching a `name/*` row.
layout_paths() {
	awk '{ sub(/\r$/, "") } /^```text/ { f = 1; next } /^```/ { if (f) exit } f' "$MAP" | awk '
		{
			line = $0
			indent = 0
			while (indent < length(line) && substr(line, indent + 1, 1) ~ /[ \t]/) indent++
			rest = substr(line, indent + 1)
			if (rest == "") next

			while (depth > 0 && stack_indent[depth] >= indent) depth--

			prefix = ""
			for (i = 1; i <= depth; i++) prefix = prefix stack_name[i]

			if (rest ~ /^[^ \t]+\/[ \t]*$/) {
				split(rest, a, /[ \t]/)
				depth++
				stack_indent[depth] = indent
				stack_name[depth] = a[1]
				next
			}

			split(rest, a, /[ \t]/)
			print prefix a[1]
		}
	'
}

# A trailing / and a trailing /* denote the same artefact (§2.2).
norm() { sed 's:/\*$:/:'; }

# True when PATTERN matches at least one existing path.
pattern_exists() {
	# Unquoted, so the shell expands the glob.
	# shellcheck disable=SC2086
	set -- $1
	[ -e "$1" ]
}

# ---------------------------------------------------------------- map

check_map() {
	group map

	[ -f "$MAP" ] || { fail "no map at $MAP" "§2.1 requires one in the repository root"; return; }

	arts=$(table_paths '## Artefacts' | norm | sort)
	lifes=$(table_paths '## Lifecycle' | norm | sort)
	lays=$(layout_paths | norm | sort)

	# Split on newlines only, so a path may contain spaces.
	files=$(doc_files)

	# §2.6 - name.md never sits beside a directory name/: the directory's entry point is
	# name/README.md. The root files a tool or convention looks for - the map, README.md, AGENTS.md and its aliases,
	# CHANGELOG.md - are exempt, since they cannot move into a directory. The directory's name must
	# match exactly: on a case-insensitive filesystem `[ -d AGENTS ]` also finds agents/, so find,
	# which compares the names the directory lists, confirms it.
	# shellcheck disable=SC2016  # the backticks are literal Markdown
	root_aliases=$(section "$MAP" '## Artefacts' | grep '\*\*Alias\*\*' |
		sed -n 's/^| `\([^`/]*\)`.*/\1/p')
	set -f
	oldifs=$IFS
	IFS=$NL
	for f in $files; do
		case $f in
		"$MAP" | README.md | AGENTS.md | CHANGELOG.md) continue ;;
		*/*) ;;
		*) if within "$root_aliases" "$f"; then continue; fi ;;
		esac
		d=${f%.md}
		[ -d "$d" ] || continue
		[ -n "$(find "$(dirname "$d")" -maxdepth 1 -type d -name "$(basename "$d")")" ] || continue
		fail "$f sits beside $d/" "§2.6 - move it to $d/README.md, or give it another name"
	done
	IFS=$oldifs
	set +f

	# The checks below read the artefacts table, so without one they report only noise - every
	# documentation file unmapped.
	if [ -z "$arts" ]; then
		if awk '{ sub(/\r$/, "") } /^## Artifacts *$/ { found = 1; exit } END { exit !found }' "$MAP"; then
			fail "the artefacts table names nothing" "§2.2 - rename the '## Artifacts' heading '## Artefacts'"
		else
			fail "the artefacts table names nothing" "§2.2 - is the heading exactly '## Artefacts'?"
		fi
		return
	fi

	# §2.2 - all three lists name the same set, artefacts table authoritative.
	# Globbing off: these lists contain patterns like docs/decisions/*.md, and an
	# unquoted loop would expand them into the files they match.
	set -f
	for a in $arts; do
		within "$lifes" "$a" ||
			fail "$a is in the artefacts table but not the lifecycle table" "§2.2"
		within "$lays" "$a" ||
			fail "$a is in the artefacts table but not the layout block" "§2.2"
	done
	for l in $lifes; do
		within "$arts" "$l" ||
			fail "$l is in the lifecycle table but not the artefacts table" "§2.2 - the table is authoritative"
	done
	for l in $lays; do
		within "$arts" "$l" ||
			fail "$l is in the layout block but not the artefacts table" "§2.2 - the table is authoritative"
	done

	# §2.3 - every artefact the map names exists.
	for a in $arts; do
		set +f
		pattern_exists "$a" ||
			fail "the map names $a but nothing matches it" "§2.3 - create it, or remove the row"
		set -f
	done

	# §2.4 - every documentation file appears in the map.
	oldifs=$IFS
	IFS=$NL
	for f in $files; do
		hit=1
		for a in $arts; do
			# shellcheck disable=SC2254
			case "$f" in $a|"${a%/}"/*) hit=0; break ;; esac
		done
		[ "$hit" -eq 0 ] ||
			fail "$f is not named in the map" "§2.4 - add a row, or move it under an archive"
	done
	IFS=$oldifs
	set +f

	# §2.7 - the property columns. A map from before the content column has a Tense column whose
	# every value would fail, so report that once.
	if section "$MAP" '## Artefacts' | grep -q '^| *Artefact *| *[^|]*| *Tense *|'; then
		fail "the artefacts table has a Tense column" "§2.7 - rename it Content and give each row a content value"
		return 0
	fi

	# §2.7 - content, mutability and audience come from closed sets: free text lets near-duplicates
	# escape on phrasing. Artefacts sharing all three are reported as a prompt to check, not a
	# failure (ADR-0002). Aliases, which hold no content of their own, are exempt. One awk pass
	# prints a tab-separated line per finding: a kind, the artefact, and the value.
	hits=$(section "$MAP" '## Artefacts' | grep '^| `' | grep -v '\*\*Alias\*\*' | awk -F' *[|] *' '
		BEGIN {
			split("routing orientation behaviour deviation rationale intent history finding vocabulary procedure coverage index source template", t, " ")
			for (i in t) contents[t[i]] = 1
			n = split("rewritten in place|amendable|append-only|immutable|volatile|disposable|generated", m, "|")
			for (i = 1; i <= n; i++) muts[m[i]] = 1
			split("owner contributor consumer end-user operator", r, " ")
			for (i in r) roles[r[i]] = 1
		}
		function norm_pair(a, b) {
			return (a < b) ? (a " + " b) : (b " + " a)
		}
		# The parts of one container, its entry point included, share properties by design (§2.6).
		function is_exempt_pair(a, b,  pa, pb) {
			if (a ~ /^docs\/[^\/]+\// && b ~ /^docs\/[^\/]+\//) {
				split(a, pa, "/"); split(b, pb, "/");
				if (pa[2] == pb[2]) return 1
			}
			return 0
		}
		{
			art = $2
			gsub(/`/, "", art)
			if (!($4 in contents)) print "content\t" art "\t" $4
			if (!($5 in muts)) print "mut\t" art "\t" $5
			# Each role once, optionally marked "(agents)" or "(humans)", in any order: sorted
			# here so that order does not hide a shared triple.
			k = split($6, items, /, */)
			if (k == 0) print "aud\t" art "\t" $6
			for (i = 1; i <= k; i++) {
				role = items[i]
				sub(/ \((agents|humans)\)$/, "", role)
				if (!(role in roles)) print "aud\t" art "\t" items[i]
				for (j = i; j > 1 && items[j - 1] > items[j]; j--) {
					x = items[j]; items[j] = items[j - 1]; items[j - 1] = x
				}
			}
			# §2.8 - Product and template artefacts are exempt from instance duplicate-property
			# checks.
			if ($3 ~ /^\*\*(Product|Template)/) next

			aud = ""
			for (i = 1; i <= k; i++) aud = aud (i > 1 ? ", " : "") items[i]
			key = $4 " | " $5 " | " aud

			if (!(key in count)) {
				order[++c] = key
				count[key] = 0
			}
			idx = ++count[key]
			arts_by_key[key, idx] = art
		}
		END {
			for (i = 1; i <= c; i++) {
				key = order[i]
				narts = count[key]
				if (narts < 2) continue
				for (j = 1; j <= narts; j++) {
					for (k = j + 1; k <= narts; k++) {
						a1 = arts_by_key[key, j]
						a2 = arts_by_key[key, k]
						if (!is_exempt_pair(a1, a2)) {
							pair_key = norm_pair(a1, a2)
							if (!(pair_key in reported)) {
								reported[pair_key] = 1
								print "share\t" a1 ", " a2 "\t" key
							}
						}
					}
				}
			}
		}
	')
	set -f
	oldifs=$IFS
	IFS=$NL
	for hit in $hits; do
		IFS=$oldifs
		kind=${hit%%"$TAB"*}
		art=${hit#*"$TAB"}
		val=${art#*"$TAB"}
		art=${art%%"$TAB"*}
		case "$kind" in
			content) fail "$art has content '$val'" "§2.7 - see the Property values table" ;;
			mut) fail "$art has mutability '$val'" "§2.7 - see the permitted set" ;;
			aud) fail "$art has audience '$val'" "§2.7 - owner, contributor, consumer, end-user, operator" ;;
			share) warn "$art share [$val]" "§2.7 - merge them, or mark one an alias" ;;
		esac
		IFS=$NL
	done
	IFS=$oldifs
	set +f
	return 0
}

# ---------------------------------------------------------------- adr

# §3.4 - research notes are named and numbered as decision records are. The template is skipped.
check_research() {
	[ -d docs/research ] || return 0
	set +f
	hits=$(find docs/research -maxdepth 1 -name '*.md' | sed 's:.*/::' | sort | awk '
		$0 == "0000-template.md" { next }
		!/^[0-9][0-9][0-9][0-9]-[a-z0-9]+(-[a-z0-9]+)*\.md$/ { print "misnamed " $0; next }
		{ n = substr($0, 1, 4); if (seen[n]++ == 1) print "dupe " n }')
	set -f
	oldifs=$IFS
	IFS=$NL
	for hit in $hits; do
		IFS=$oldifs
		case "$hit" in
			misnamed*) fail "docs/research/${hit#* } is misnamed" "§3.4 - NNNN-kebab-case-title.md" ;;
			dupe*) fail "research note number ${hit#* } is used more than once" "§3.4 - numbers are unique" ;;
		esac
		IFS=$NL
	done
	IFS=$oldifs
	set +f
}

check_adr() {
	group adr
	dir=docs/decisions
	check_citations
	check_research
	[ -d "$dir" ] || return 0

	# §4.3 - the generated decisions index is up to date. It is regenerated outside the tree. Check
	# it before the record early return: an index may be stale while the directory holds no records.
	idx="$dir/README.md"
	# The generator is looked for beside this script: where both were copied, or a hook runner's
	# cache. An index without the generated header is maintained by hand, so is not compared (§3.1).
	generator=$(dirname "$0")/doc-kit-index-decisions.sh
	if [ -f "$idx" ] && [ -f "$generator" ] &&
		head -n 1 "$idx" | grep -q '^<!-- Generated by doc-kit-index-decisions\.sh'; then
		# An absolute path is usually a hook runner's cache, which is no use to name.
		case "$generator" in
		/* | [A-Za-z]:*) regen='regenerate it with doc-kit-index-decisions.sh (§4.3)' ;;
		*) regen="run 'sh $generator' to regenerate (§4.3)" ;;
		esac
		gen=$(mktemp -d)
		out="$gen/README.md"
		if ! sh "$generator" "$out" "$dir"; then
			fail "$idx could not be regenerated" "see the error above (§4.3)"
		elif ! cmp -s "$idx" "$out"; then
			fail "$idx is out of date" "$regen"
		fi
		rm -rf "$gen"
	fi

	pattern_exists "$dir/*.md" || return 0

	# One awk pass over every record, printing one tab-separated line per failure: a kind, the
	# file, and the status where the message needs it. A placeholder - the template's {...} -
	# counts as missing. The template itself (0000-*) is skipped, but its number still counts.
	hits=$(awk '
		function flush() {
			if (f == "" || skip) return
			if (base !~ /^[0-9][0-9][0-9][0-9]-[a-z0-9]+(-[a-z0-9]+)*\.md$/) print "misnamed\t" f
			if (status == "") print "nostatus\t" f
			else if (status !~ /^(proposed|accepted|rejected|deprecated)$/) print "status\t" f "\t" status
			if (!date) print "nodate\t" f
			if (status != "" && status != "proposed") {
				if (!dm) print "nodm\t" f "\t" status
			}
			if (fnum != "" && !hnum) print "hnum\t" f
			if (!h1) print "heading\t" f "\t## Context and Problem Statement"
			if (!h2) print "heading\t" f "\t## Considered Options"
			if (!h3) print "heading\t" f "\t## Decision Outcome"
		}
		function start(name) {
			f = name
			done[f] = 1
			base = f
			sub(/.*\//, "", base)
			skip = (base ~ /^0000-/ || base == "README.md")
			if (base ~ /^[0-9][0-9][0-9][0-9]-/) {
				seen[substr(base, 1, 4)]++
				fnum = substr(base, 1, 4)
				sub(/^0+/, "", fnum)
			} else {
				fnum = ""
			}
			status = ""; date = dm = hnum = h1 = h2 = h3 = 0
			in_yaml = 0
		}
		{ sub(/\r$/, "") }
		FNR == 1 { flush(); start(FILENAME) }
		skip { next }
		FNR == 1 && /^---$/ { in_yaml = 1; next }
		in_yaml && /^---$/ { in_yaml = 0; next }
		in_yaml && status == "" && /^status: *"?[^"]*"? *$/ {
			s = $0
			sub(/^status: */, "", s)
			sub(/ *$/, "", s)
			gsub(/"/, "", s)
			status = s
		}
		in_yaml && /^date:/ {
			d = $0
			sub(/^date:[ \t]*"?/, "", d)
			sub(/"?[ \t]*$/, "", d)
			if (d != "" && d !~ /^\{/) date = 1
		}
		in_yaml && /^decision-makers: *[^ {]/ && !/^decision-makers: *("[ \t]*"|\047[ \t]*\047|\[[ \t]*\])[ \t]*$/ { dm = 1 }
		!in_yaml && !hnum && /^# [0-9]+\.[ \t]+[^ \t]/ {
			n = $0
			sub(/^# /, "", n)
			sub(/\..*/, "", n)
			sub(/^0+/, "", n)
			if (n == fnum) hnum = 1
		}
		!in_yaml && index($0, "## Context and Problem Statement") { h1 = 1 }
		!in_yaml && index($0, "## Considered Options") { h2 = 1 }
		!in_yaml && index($0, "## Decision Outcome") { h3 = 1 }
		END {
			flush()
			# An empty file has no first line, so it is visited here.
			for (i = 1; i < ARGC; i++) if (!(ARGV[i] in done)) { start(ARGV[i]); flush() }
			for (k in seen) if (seen[k] > 1) print "dupe\t" k
		}
	' "$dir"/*.md)

	set -f
	oldifs=$IFS
	IFS=$NL
	for hit in $hits; do
		IFS=$oldifs
		kind=${hit%%"$TAB"*}
		f=${hit#*"$TAB"}
		arg=${f#*"$TAB"}
		f=${f%%"$TAB"*}
		case "$kind" in
			misnamed) fail "$f is misnamed" "§3.1 - NNNN-kebab-case-title.md" ;;
			nostatus) fail "$f has no status" "§3.1 - MADR front-matter" ;;
			status) fail "$f has status '$arg'" "§3.1 - proposed, accepted, rejected or deprecated" ;;
			nodate) fail "$f has no date" "§3.1" ;;
			nodm) fail "$f is '$arg' but names no decision-makers" "§3.1 - who decided?" ;;
			hnum) fail "$f has no numbered heading matching its filename" "§3.1 - '# N. Question'" ;;
			heading) fail "$f has no '$arg'" "§3.1 - MADR minimal template" ;;
			dupe) fail "ADR number $f is used more than once" "§3.1 - numbers are unique" ;;
		esac
		IFS=$NL
	done
	IFS=$oldifs
	set +f

	return 0
}

# §3.1 - every bare ADR-NNNN names a record in docs/decisions/, and no citation takes another form.
# Code - fenced blocks and inline spans - and the text of links to other sites are not citations.
# Only documentation files are read (§1).
check_citations() {
	scan=$(doc_files)
	set -f
	oldifs=$IFS

	# The file names arrive on stdin, one per line, so a name may contain spaces. Each hit is
	# a kind, the file, the line number and the token, separated by tabs.
	hits=$(printf '%s' "$scan" | awk '
		{
			name = $0
			# Labels of reference definitions that point to other sites: a reference-style
			# link to one is not a citation, as an inline link to one is not.
			split("", ext)
			fence = 0
			while ((getline raw < name) > 0) {
				sub(/\r$/, "", raw)
				if (raw ~ /^[ \t]*(```|~~~)/) { fence = !fence; continue }
				if (!fence && raw ~ /^\[[^]]*\]: *<?https?:/)
					ext[tolower(substr(raw, 2, index(raw, "]") - 2))] = 1
			}
			close(name)
			fence = 0
			no = 0
			while ((getline raw < name) > 0) {
				sub(/\r$/, "", raw)
				no++
				if (raw ~ /^[ \t]*(```|~~~)/) { fence = !fence; continue }
				if (fence || raw ~ /^\[[^]]*\]: /) continue
				line = raw
				gsub(/`[^`]*`/, "", line)
				gsub(/\[[^]]*\]\(https?:[^)]*\)/, "", line)
				# [text][label], [text][] and [text]: drop the link when its label is
				# external, else keep [text].
				out = ""
				while (match(line, /\[[^]]*\](\[[^]]*\])?/)) {
					seg = substr(line, RSTART, RLENGTH)
					txt = substr(seg, 2, index(seg, "]") - 2)
					lab = substr(seg, index(seg, "]") + 1)
					lab = (lab == "" || lab == "[]") ? txt : substr(lab, 2, length(lab) - 2)
					out = out substr(line, 1, RSTART - 1) ((tolower(lab) in ext) ? "" : "[" txt "]")
					line = substr(line, RSTART + RLENGTH)
				}
				line = out line
				while (match(line, /(^|[^A-Za-z0-9])[Aa][Dd][Rr][- ]?[0-9]+/)) {
					tok = substr(line, RSTART, RLENGTH)
					if (tok !~ /^[Aa]/) tok = substr(tok, 2)
					kind = tok ~ /^ADR-[0-9][0-9][0-9][0-9]$/ ? "cite" : "form"
					print kind "\t" name "\t" no "\t" tok
					line = substr(line, RSTART + RLENGTH)
				}
			}
			close(name)
		}
	')

	IFS=$NL
	for hit in $hits; do
		IFS=$oldifs
		kind=${hit%%"$TAB"*}
		rest=${hit#*"$TAB"}
		f=${rest%%"$TAB"*}
		rest=${rest#*"$TAB"}
		no=${rest%%"$TAB"*}
		tok=${rest#*"$TAB"}
		case "$kind" in
			cite)
				set +f
				pattern_exists "$dir/${tok#ADR-}-*.md" ||
					fail "$f:$no cites $tok, which does not exist" "§3.1 - a bare ID names a record here; link to another repository's"
				set -f
				;;
			form) fail "$f:$no cites '$tok'" "§3.1 - cite a record as ADR-NNNN" ;;
		esac
		IFS=$NL
	done
	IFS=$oldifs
	set +f
}

# ---------------------------------------------------------------- plan

check_plan() {
	group plan
	plan=docs/plan.md
	[ -f "$plan" ] || plan=docs/plan/README.md
	[ -f "$plan" ] || return 0

	# One awk pass: `done N` for a heading marked complete, `type N` for an entry (a `##` heading)
	# with no valid type tag beneath it, `example N` for the template's example entry. Lowercase
	# "done" counts only when set off as a marker - "(done)", "- done" - so a title like "Define
	# done" passes. A fenced block, such as the entry format shown in a preamble, holds no entries.
	hits=$(awk '
		function flush() { if (h && !t) print "type " h }
		{ sub(/\r$/, "") }
		/^ ? ? ?(```|~~~)/ { fenced = !fenced; next }
		fenced { next }
		/^## Short title, imperative$/ { print "example " NR }
		/^#+ / {
			l = tolower($0)
			if (l ~ /~~|\[x\]|[(\[](done|completed?)[)\]]|[-:] *(done|completed?) *$/ ||
				$0 ~ /(^|[^A-Za-z])(DONE|COMPLETED?)([^A-Za-z]|$)/) print "done " NR
		}
		/^## / { flush(); h = NR; t = 0; next }
		/^\*\*Type:\*\* (bug|debt|feature|docs)([ -]|$)/ { t = 1 }
		END { flush() }
	' "$plan")

	# Fed from a variable, not a pipe: a piped `while` runs in a subshell, and increments to
	# `failures` would be lost.
	set -f
	oldifs=$IFS
	IFS=$NL
	for hit in $hits; do
		IFS=$oldifs
		no=${hit#* }
		case "$hit" in
			done*) fail "$plan:$no looks like a completed entry" "§3.3 - delete entries when done, do not annotate" ;;
			type*) fail "$plan:$no has no valid type tag" "§3.3 - bug, debt, feature or docs" ;;
			example*) fail "$plan:$no is the template's example entry" "§2.5 - replace it or delete it" ;;
		esac
	done
	IFS=$oldifs
	set +f
	return 0
}

# ---------------------------------------------------------------- main

[ $# -gt 0 ] || set -- map adr plan
for want in "$@"; do
	case "$want" in
		map) check_map ;;
		adr) check_adr ;;
		plan) check_plan ;;
		*) printf 'unknown check: %s (map, adr, plan)\n' "$want" >&2; exit 2 ;;
	esac
done

if [ "$failures" -eq 0 ]; then
	if [ "$warnings" -eq 0 ]; then
		printf 'doc-kit: checks passed (%s)\n' "$*"
	else
		printf 'doc-kit: checks passed (%s) - %s warning(s), see above\n' "$*" "$warnings"
	fi
else
	printf '\ndoc-kit: %s failure(s)' "$failures" >&2
	[ "$warnings" -eq 0 ] || printf ', %s warning(s)' "$warnings" >&2
	printf '\n' >&2
	exit 1
fi
