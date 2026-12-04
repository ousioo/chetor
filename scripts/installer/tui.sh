#!/usr/bin/env bash
# CHETOR terminal wizard. Source after operations.sh; presentation stays here.

TUI_REPLY=''
TUI_ACTION=''
TUI_SELECTED=-1
TUI_INTERACTIVE=no
TUI_RAW_ACTIVE=no
TUI_STTY_STATE=''
TUI_ABORT=0
TUI_TTY_DEVICE=/dev/tty
TUI_LAST_STATUS=0
TUI_CHOICE=''
TUI_VERSION=''
TUI_COLUMNS=80
TUI_ROWS=24
TUI_DRAW_LINES=()
TUI_DRAW_WIDTHS=()
TUI_INPUT_ROW=-1
TUI_INPUT_COL=0
TUI_DRAW_TOP=1
TUI_COLOR_CODE=''
TUI_RESET_CODE=''
TUI_BG_CODE=''
TUI_MENU_BODY=''
TUI_SOURCE_TEMP=''
TUI_SOURCE_COMMIT=''

tui_color() {
    local color=${1:-141}
    TUI_COLOR_CODE=''
    if [[ $TUI_INTERACTIVE == yes && ${TERM:-dumb} != dumb ]]; then printf -v TUI_COLOR_CODE '\033[38;5;%sm' "$color"; fi
}
tui_reset() {
    TUI_RESET_CODE=''
    if [[ $TUI_INTERACTIVE == yes && ${TERM:-dumb} != dumb ]]; then TUI_RESET_CODE=$'\033[0m'; fi
}
tui_color_bg_selected() {
    TUI_BG_CODE=''
    if [[ $TUI_INTERACTIVE == yes && ${TERM:-dumb} != dumb ]]; then TUI_BG_CODE=$'\033[48;5;60m\033[97m'; fi
}
tui_dimensions() {
    local size
    TUI_COLUMNS=${COLUMNS:-80}; TUI_ROWS=${LINES:-24}
    if [[ $TUI_INTERACTIVE == yes && -t 0 ]]; then
        size=$(stty size <"$TUI_TTY_DEVICE" 2>/dev/null) || size=''
        if [[ $size =~ ^([0-9]+)[[:space:]]+([0-9]+)$ ]]; then
            TUI_ROWS=${BASH_REMATCH[1]}; TUI_COLUMNS=${BASH_REMATCH[2]}
        fi
    fi
    [[ $TUI_COLUMNS =~ ^[0-9]+$ ]] || TUI_COLUMNS=80
    [[ $TUI_ROWS =~ ^[0-9]+$ ]] || TUI_ROWS=24
    (( TUI_COLUMNS >= 1 )) || TUI_COLUMNS=1
    (( TUI_ROWS >= 1 )) || TUI_ROWS=1
}
tui_version() {
    local root
    [[ -n $TUI_VERSION && $TUI_VERSION != 'version unavailable' ]] && return 0
    root=${TUI_CONTEXT:-${INSTALLER_ROOT:-$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.." && pwd)}} || return 1
    if [[ ! -f $root/Cargo.toml && -n ${INSTALLER_ROOT:-} && -f $INSTALLER_ROOT/Cargo.toml ]]; then root=$INSTALLER_ROOT; fi
    TUI_VERSION=$(awk -F '"' '$1 ~ /^version[[:space:]]*=/ { print $2; exit }' "$root/Cargo.toml" 2>/dev/null)
    [[ -n $TUI_VERSION ]] || TUI_VERSION=candidate
}
tui_add_line() {
    TUI_DRAW_LINES+=("$1")
    TUI_DRAW_WIDTHS+=("$2")
}
tui_wrap_add() {
    local text=$1 width=$2 color=${3:-245} part raw
    (( width >= 1 )) || width=1
    while IFS= read -r part; do
        tui_color "$color"; tui_reset
        raw="${TUI_COLOR_CODE}${part}${TUI_RESET_CODE}"
        tui_add_line "$raw" "${#part}"
    done < <(printf '%s\n' "$text" | fold -s -w "$width")
}
tui_rule() {
    local left=$1 middle=$2 right=$3 width=$4 fill
    (( width >= 2 )) || width=2
    printf -v fill '%*s' "$((width - 2))" ''
    fill=${fill// /─}
    tui_color 183; tui_reset
    TUI_RULE="${TUI_COLOR_CODE}$left$fill$right${TUI_RESET_CODE}"
}
tui_logo_row() {
    local row=$1 pattern='0111110 1100000 1001110 1010200 1001110 1100000 0111110'
    local -a patterns=()
    local digits value raw='' index
    read -r -a patterns <<< "$pattern"
    digits=${patterns[row]}
    for ((index=0; index<${#digits}; index++)); do
        value=${digits:index:1}
        case $value in
            0) raw+='  ';;
            1) tui_color 141; tui_reset; raw+="${TUI_COLOR_CODE}██${TUI_RESET_CODE}";;
            2) tui_color 78; tui_reset; raw+="${TUI_COLOR_CODE}██${TUI_RESET_CODE}";;
        esac
    done
    TUI_LOGO_ROW=$raw
}
tui_add_header() {
    local row raw brand width brand_width max_brand=21 version_text padded bold
    tui_version || true
    version_text="v$TUI_VERSION"
    bold=$'\033[1m'
    if (( TUI_COLUMNS >= 36 )); then
        for ((row=0; row<7; row++)); do
            tui_logo_row "$row"; raw=$TUI_LOGO_ROW
            case $row in
                0) brand='H E T O R'; tui_color 97; tui_reset; raw+="  ${TUI_COLOR_CODE}${bold}${brand}${TUI_RESET_CODE}";;
                1) brand='INSTALLATION WIZARD'; tui_color 183; tui_reset; raw+="  ${TUI_COLOR_CODE}${brand}${TUI_RESET_CODE}";;
                2) brand=$version_text; tui_color 78; tui_reset; raw+="  ${TUI_COLOR_CODE}${brand}${TUI_RESET_CODE}";;
                *) brand='';;
            esac
            brand_width=${#brand}
            (( brand_width > max_brand )) && max_brand=$brand_width
            width=$((14 + 2 + max_brand))
            printf -v padded '%*s' "$((max_brand - brand_width))" ''
            raw+=$padded
            tui_add_line "$raw" "$width"
        done
    else
        for ((row=0; row<7; row++)); do
            tui_logo_row "$row"; raw=$TUI_LOGO_ROW
            if (( row == 3 && TUI_COLUMNS >= 24 )); then
                brand='H E T O R'; tui_color 97; tui_reset; raw+=" ${TUI_COLOR_CODE}${bold}${brand}${TUI_RESET_CODE}"
                tui_add_line "$raw" "$((14 + 1 + ${#brand}))"
            else tui_add_line "$raw" 14; fi
        done
        if (( TUI_COLUMNS < 24 )); then tui_wrap_add 'H E T O R' "$((TUI_COLUMNS < 22 ? TUI_COLUMNS : 20))" 97; fi
        tui_wrap_add 'INSTALLATION WIZARD' "$((TUI_COLUMNS < 22 ? TUI_COLUMNS : 20))" 183
        tui_color 78; tui_reset; tui_add_line "${TUI_COLOR_CODE}${version_text}${TUI_RESET_CODE}" "${#version_text}"
    fi
}
tui_emit_lines() {
    local count=${#TUI_DRAW_LINES[@]} index row left
    if [[ $TUI_INTERACTIVE == yes ]]; then
        printf '\033[?25l\033[2J'
        row=$(((TUI_ROWS - count) / 2 + 1)); (( row < 1 )) && row=1
        TUI_DRAW_TOP=$row
        for ((index=0; index<count; index++)); do
            left=$(((TUI_COLUMNS - TUI_DRAW_WIDTHS[index]) / 2 + 1)); (( left < 1 )) && left=1
            printf '\033[%d;%dH%s' "$row" "$left" "${TUI_DRAW_LINES[index]}"
            row=$((row + 1))
        done
        if (( TUI_INPUT_ROW >= 0 )); then
            index=$(( TUI_DRAW_TOP + TUI_INPUT_ROW ))
            left=$(((TUI_COLUMNS - TUI_DRAW_WIDTHS[TUI_INPUT_ROW]) / 2 + 1 + TUI_INPUT_COL)); (( left < 1 )) && left=1
            printf '\033[%d;%dH' "$index" "$left"
        fi
    else
        for ((index=0; index<count; index++)); do printf '%s\n' "${TUI_DRAW_LINES[index]}"; done
    fi
}
tui_screen() {
    local title=$1 body=${2-} input_prompt=${3-} selected=${4:--1}
    local -a options=()
    if (( $# >= 4 )); then shift 4; else shift "$#"; fi
    options=("$@")
    local panel_width inner index line part raw padded footer option_text
    TUI_DRAW_LINES=(); TUI_DRAW_WIDTHS=(); TUI_INPUT_ROW=-1; TUI_INPUT_COL=0
    tui_dimensions
    tui_add_header
    tui_add_line '' 0
    panel_width=$((TUI_COLUMNS - 2)); (( panel_width > 66 )) && panel_width=66
    (( panel_width > TUI_COLUMNS )) && panel_width=$TUI_COLUMNS
    (( panel_width < 6 )) && panel_width=$TUI_COLUMNS
    inner=$((panel_width - 4)); (( inner < 1 )) && inner=1
    tui_rule '┌' '─' '┐' "$panel_width"; tui_add_line "$TUI_RULE" "$panel_width"
    tui_color 97; tui_reset
    printf -v padded '%-*s' "$inner" " $title"
    raw="│ ${TUI_COLOR_CODE}$padded${TUI_RESET_CODE} │"
    tui_add_line "$raw" "$panel_width"
    tui_rule '├' '─' '┤' "$panel_width"; tui_add_line "$TUI_RULE" "$panel_width"
    if [[ -n $body ]]; then
        while IFS= read -r line || [[ -n $line ]]; do
            while IFS= read -r part; do
                tui_color 245; tui_reset; printf -v padded '%-*s' "$inner" "$part"; raw="│ ${TUI_COLOR_CODE}$padded${TUI_RESET_CODE} │"
                tui_add_line "$raw" "$panel_width"
            done < <(printf '%s\n' "$line" | fold -s -w "$inner")
        done <<< "$body"
    fi
    if (( selected >= 0 && ${#options[@]} > 0 )); then
        local item_index=0
        for option_text in "${options[@]}"; do
            while IFS= read -r part; do
                if (( item_index == selected )); then
                    tui_color_bg_selected; tui_reset; printf -v padded '%-*s' "$inner" " $part"; raw="│${TUI_BG_CODE} $padded ${TUI_RESET_CODE}│"
                else
                    tui_color 245; tui_reset; printf -v padded '%-*s' "$inner" " $part"; raw="│ ${TUI_COLOR_CODE}$padded${TUI_RESET_CODE} │"
                fi
                tui_add_line "$raw" "$panel_width"
            done < <(printf '%s\n' "$option_text" | fold -s -w "$((inner - 1 > 0 ? inner - 1 : 1))")
            item_index=$((item_index + 1))
        done
    fi
    if [[ -n $input_prompt ]]; then
        tui_color 245; tui_reset
        while IFS= read -r part; do
            TUI_INPUT_ROW=${#TUI_DRAW_LINES[@]}
            TUI_INPUT_COL=$((2 + ${#part}))
            printf -v padded '%-*s' "$inner" "$part"
            raw="│ ${TUI_COLOR_CODE}${padded}${TUI_RESET_CODE} │"
            tui_add_line "$raw" "$panel_width"
        done < <(printf '%s\n' "$input_prompt" | fold -s -w "$inner")
    fi
    tui_rule '└' '─' '┘' "$panel_width"; tui_add_line "$TUI_RULE" "$panel_width"
    if (( TUI_COLUMNS < 40 )); then footer='↑↓ Enter b q'
    elif [[ $TUI_INTERACTIVE == yes ]]; then footer='↑/↓ move   Enter select   b back   q cancel'
    else footer='Numbers select   b back   q cancel'; fi
    tui_wrap_add "$footer" "$TUI_COLUMNS" 245
    tui_emit_lines
}
tui_panel() { tui_screen "$1" "$2"; }
tui_restore_terminal() {
    [[ $TUI_INTERACTIVE != yes ]] || printf '\033[?25h'
    if [[ $TUI_RAW_ACTIVE == yes && -n $TUI_STTY_STATE ]]; then
        stty "$TUI_STTY_STATE" <"$TUI_TTY_DEVICE" 2>/dev/null || true
        TUI_RAW_ACTIVE=no
        TUI_STTY_STATE=''
        printf '\n'
    fi
}
tui_signal() {
    TUI_ABORT=$1
    tui_restore_terminal
}
tui_prepare() {
    TUI_ABORT=0
    TUI_INTERACTIVE=no
    TUI_TTY_DEVICE=${CHETOR_TUI_TTY_DEVICE:-/dev/tty}
    if [[ ${CHETOR_TUI_FORCE_PLAIN:-0} != 1 && -t 1 && -r $TUI_TTY_DEVICE ]]; then TUI_INTERACTIVE=yes; fi
}
tui_read_line() {
    local secret=${1:-no} status=0
    TUI_REPLY=''; TUI_ACTION=''
    [[ $TUI_INTERACTIVE != yes ]] || printf '\033[?25h'
    if [[ $TUI_INTERACTIVE == yes && $secret == yes ]]; then
        if [[ $TUI_RAW_ACTIVE != yes ]]; then
            TUI_STTY_STATE=$(stty -g <"$TUI_TTY_DEVICE" 2>/dev/null) || { TUI_ACTION=cancel; return 3; }
            TUI_RAW_ACTIVE=yes
            stty -echo <"$TUI_TTY_DEVICE" 2>/dev/null || { tui_restore_terminal; TUI_ACTION=cancel; return 3; }
        fi
        if IFS= read -r TUI_REPLY <"$TUI_TTY_DEVICE"; then status=0; else status=$?; fi
        tui_restore_terminal
    elif [[ $TUI_INTERACTIVE == yes ]]; then
        if IFS= read -r TUI_REPLY <"$TUI_TTY_DEVICE"; then status=0; else status=$?; fi
    elif [[ $secret == yes ]]; then
        if IFS= read -r -s TUI_REPLY; then status=0; else status=$?; fi
    else
        if IFS= read -r TUI_REPLY; then status=0; else status=$?; fi
    fi
    if (( status != 0 )); then
        [[ $secret != yes ]] || printf '\n'
        [[ $TUI_INTERACTIVE != yes ]] || printf '\033[?25l'
        TUI_ACTION=cancel
        return 3
    fi
    [[ $secret != yes ]] || printf '\n'
    [[ $TUI_INTERACTIVE != yes ]] || printf '\033[?25l'
    case $TUI_REPLY in
        b|B|:back) TUI_ACTION=back; return 3;;
        q|Q|:cancel) TUI_ACTION=cancel; return 4;;
    esac
}
tui_prompt() {
    local title=$1 label=$2 default=${3-} secret=${4:-no} hint=${5-} body
    if [[ $secret == yes && $TUI_INTERACTIVE == yes && $TUI_RAW_ACTIVE != yes ]]; then
        TUI_STTY_STATE=$(stty -g <"$TUI_TTY_DEVICE" 2>/dev/null) || return 3
        TUI_RAW_ACTIVE=yes
        stty -echo <"$TUI_TTY_DEVICE" 2>/dev/null || { tui_restore_terminal; return 3; }
    fi
    if [[ -z $hint && $secret == yes ]]; then hint='b back, q cancel. Input hidden.'
    elif [[ -z $hint && -n $default ]]; then hint="Default: $default. Enter keeps default; b back; q cancel."
    elif [[ -z $hint ]]; then hint='b back, q cancel.'; fi
    body=$hint
    tui_screen "$title" "$body" '> '
    tui_read_line "$secret" || return $?
    if [[ -z $TUI_REPLY && -n $default ]]; then TUI_REPLY=$default; fi
}
tui_choose() {
    local title=$1; shift
    local -a options=("$@")
    local count=${#options[@]} input key sequence status index
    TUI_SELECTED=0; TUI_ACTION=''; TUI_CHOICE=''
    (( count > 0 )) || return 2
    while :; do
        sequence=''
        if [[ $TUI_INTERACTIVE == yes ]]; then tui_screen "$title" "$TUI_MENU_BODY" '' "$TUI_SELECTED" "${options[@]}"
        else tui_screen "$title" "$TUI_MENU_BODY" 'Selection: ' "$TUI_SELECTED" "${options[@]}"; fi
        if [[ $TUI_INTERACTIVE == yes && ${CHETOR_TUI_KEY_FD:-} =~ ^[0-9]+$ ]]; then
            if IFS= read -r -s -n1 -u "$CHETOR_TUI_KEY_FD" key; then status=0; else status=$?; fi
            if [[ $key == $'\e' ]]; then IFS= read -r -s -n2 -t 0.15 -u "$CHETOR_TUI_KEY_FD" sequence || true; fi
        elif [[ $TUI_INTERACTIVE == yes ]]; then
            TUI_STTY_STATE=$(stty -g <"$TUI_TTY_DEVICE" 2>/dev/null) || return 4
            TUI_RAW_ACTIVE=yes
            stty -echo -icanon min 1 time 0 <"$TUI_TTY_DEVICE" 2>/dev/null || { tui_restore_terminal; return 4; }
            if IFS= read -r -s -n1 key <"$TUI_TTY_DEVICE"; then status=0; else status=$?; fi
            if [[ $key == $'\e' ]]; then IFS= read -r -s -n2 -t 0.15 sequence <"$TUI_TTY_DEVICE" || true; fi
            tui_restore_terminal
        else
            IFS= read -r input || { TUI_ACTION=cancel; return 4; }
            case $input in
                b|B) TUI_ACTION=back; return 3;;
                q|Q) TUI_ACTION=cancel; return 4;;
            esac
            [[ $input =~ ^[0-9]+$ ]] && (( input >= 1 && input <= count )) || { tui_panel 'Invalid selection' 'Choose one of the listed numbers.'; continue; }
            TUI_SELECTED=$((input - 1)); TUI_CHOICE=${options[TUI_SELECTED]}; return 0
        fi
        if (( TUI_ABORT != 0 )); then TUI_ACTION=cancel; return 4; fi
        (( status == 0 )) || { TUI_ACTION=cancel; return 4; }
        case $key in
            $'\e')
                case $sequence in
                    '[A') if (( TUI_SELECTED <= 0 )); then TUI_SELECTED=$count; fi; TUI_SELECTED=$((TUI_SELECTED - 1));;
                    '[B') TUI_SELECTED=$(((TUI_SELECTED + 1) % count));;
                    '') TUI_ACTION=cancel; return 4;;
                esac
                ;;
            $'\r'|$'\n'|'') TUI_CHOICE=${options[TUI_SELECTED]}; return 0;;
            b|B) TUI_ACTION=back; return 3;;
            q|Q|$'\003') TUI_ACTION=cancel; return 4;;
            *) if [[ $key =~ ^[1-9]$ ]] && (( key <= count )); then TUI_SELECTED=$((key - 1)); fi;;
        esac
    done
}
tui_confirm() {
    local title=$1 message=$2 answer
    while :; do
        tui_screen "$title" "$message
Type yes to continue. Type no to return." '> '
        tui_read_line || return $?
        answer=${TUI_REPLY,,}
        case $answer in yes|y) return 0;; no|n) TUI_ACTION=cancel; return 4;; *) tui_panel 'Choose yes or no' 'No operation started.';; esac
    done
}
tui_container_root() {
    cd -- "${INSTALLER_ROOT:-$(dirname -- "${BASH_SOURCE[0]}")/../..}" && pwd
}
tui_local_source_valid() {
    local root=$1
    [[ -f $root/Containerfile && -f $root/Cargo.toml && -f $root/Cargo.lock &&
        -f $root/src/main.rs && -f $root/resources/default-workers/builtin.json && -f $root/web/index.html ]] || return 1
    grep -Eq '^[[:space:]]*name[[:space:]]*=[[:space:]]*"chetor"[[:space:]]*$' "$root/Cargo.toml" || return 1
    if [[ -f $root/scripts/check-installer-bundle.py ]]; then
        python3 "$root/scripts/check-installer-bundle.py" >/dev/null 2>&1 || return 1
    fi
}
tui_default_image() {
    local version=${TUI_VERSION:-}
    tui_version || true
    version=${TUI_VERSION:-unknown}
    TUI_IMAGE="localhost/chetor:${version}"
}
tui_proxy_credentials() {
    ACQUIRE_PROXY_USER=''; ACQUIRE_PROXY_PASS=''; TUI_PROXY_AUTH=''
    tui_choose 'Proxy authentication' 'No authentication' 'Username and password' || return $?
    [[ $TUI_CHOICE == 'Username and password' ]] || return 0
    TUI_PROXY_AUTH=yes
    tui_prompt 'Proxy authentication' 'Proxy username' '' no || return $?
    ACQUIRE_PROXY_USER=$TUI_REPLY
    [[ -n $ACQUIRE_PROXY_USER ]] || { tui_panel 'Invalid proxy credentials' 'Username cannot be empty.'; return 1; }
    tui_prompt 'Proxy authentication' 'Proxy password' '' yes || { unset ACQUIRE_PROXY_USER; return $?; }
    ACQUIRE_PROXY_PASS=$TUI_REPLY
    [[ -n $ACQUIRE_PROXY_PASS ]] || { unset ACQUIRE_PROXY_USER ACQUIRE_PROXY_PASS; tui_panel 'Invalid proxy credentials' 'Password cannot be empty.'; return 1; }
}
tui_connectivity_screen() {
    local result root connectivity_error
    TUI_PROXY=${TUI_PROXY:-}
    while :; do
        tui_choose '1/3 Connectivity' 'Direct connection' 'Existing proxy' 'Offline installation' || return $?
        case $TUI_CHOICE in
            'Offline installation')
                TUI_PROXY=offline TUI_MODE=archive TUI_PROXY_AUTH='' ACQUIRE_PROXY_USER='' ACQUIRE_PROXY_PASS=''
                tui_prompt 'Offline installation' 'Archive path' '' no 'Select a local image archive.' || return $?
                TUI_SOURCE=$TUI_REPLY
                tui_prompt 'Offline installation' 'Trusted archive SHA256' '' no 'Use the checksum from a trusted release channel.' || return $?
                TUI_EXPECTED=$TUI_REPLY
                [[ $TUI_EXPECTED =~ ^[a-f0-9]{64}$ ]] || { tui_panel 'Invalid checksum' 'Expected 64 lowercase hexadecimal SHA256 characters.'; continue; }
                [[ -f $TUI_SOURCE && -r $TUI_SOURCE ]] || { tui_panel 'Invalid archive' 'Archive path must name a readable local file.'; continue; }
                tui_prompt 'Offline installation' 'Image reference in archive' 'localhost/chetor:offline' no 'Use the exact image tag contained in the archive.' || return $?
                TUI_IMAGE=$TUI_REPLY
                tui_panel 'Connectivity result' 'Offline selected. No network request made. Archive SHA256 verification required before import.'
                return 0
                ;;
            'Direct connection') TUI_PROXY=direct; TUI_PROXY_AUTH=''; ACQUIRE_PROXY_USER=''; ACQUIRE_PROXY_PASS='';;
            'Existing proxy')
                while :; do
                    tui_prompt 'HTTP proxy' 'Address' '127.0.0.1' no 'Proxy host or IP address.' || return $?
                    TUI_PROXY_ADDRESS=$TUI_REPLY
                    tui_prompt 'HTTP proxy' 'Port' '10808' no 'Proxy TCP port.' || return $?
                    TUI_PROXY_PORT=$TUI_REPLY
                    if valid_port "$TUI_PROXY_PORT" && [[ $TUI_PROXY_ADDRESS =~ ^[a-zA-Z0-9.-]+$ ]]; then
                        TUI_PROXY="http://$TUI_PROXY_ADDRESS:$TUI_PROXY_PORT"
                    else
                        tui_panel 'Invalid proxy' 'Enter a valid address and port.'
                        continue
                    fi
                    valid_proxy "$TUI_PROXY" && break
                    tui_panel 'Invalid proxy' 'Enter a valid HTTP proxy address and port.'
                done
                if [[ $TUI_PROXY_AUTH != yes ]]; then
                    tui_proxy_credentials || { result=$?; [[ $TUI_ACTION == back ]] && continue; return "$result"; }
                fi
                ;;
        esac
        while :; do
            connectivity_error=''
            tui_screen '1/3 Connectivity' 'Testing selected route to trusted release services.'
            local source_url
            for source_url in https://github.com/ https://raw.githubusercontent.com/ https://registry-1.docker.io/v2/ https://deb.debian.org/ https://archive.torproject.org/ https://crates.io/ https://static.crates.io/; do
                if installer_test_connectivity "$TUI_PROXY" "$source_url"; then
                    tui_panel 'Source reachable' "$source_url: available via selected route"
                else
                    result=$?
                    connectivity_error=${INSTALLER_CONNECTIVITY_ERROR:-"request failed ($result)"}
                    tui_panel 'Source unavailable' "$source_url: $connectivity_error"
                    break
                fi
            done
            if [[ -z ${connectivity_error:-} ]]; then
                tui_panel 'Connectivity result' "Connection succeeded using ${TUI_PROXY/direct/direct connection}."
                break
            else
                result=${result:-1}
            fi
            connectivity_error=${INSTALLER_CONNECTIVITY_ERROR:-"Connectivity test failed (status $result)."}
            tui_panel 'Connectivity test failed' "Route: $TUI_PROXY
Reason: $connectivity_error
The selected route remains required. No direct fallback was attempted."
            if [[ $TUI_PROXY == direct ]]; then
                tui_choose 'Connectivity test failed' 'Retry' 'Back' || { result=$?; [[ $TUI_ACTION == back ]] && continue 2; return "$result"; }
                [[ $TUI_CHOICE == Retry ]] && continue
                continue 2
            fi
            tui_choose 'Connectivity test failed' 'Retry' 'Edit proxy' 'Back' || { result=$?; [[ $TUI_ACTION == back ]] && continue 2; return "$result"; }
            case $TUI_CHOICE in
                Retry) continue;;
                'Edit proxy')
                    while :; do
                        tui_prompt 'Edit proxy' 'Proxy URL' "$TUI_PROXY" no 'Credentials remain private and are retained for this route.' || return $?
                        TUI_PROXY=$TUI_REPLY
                        valid_proxy "$TUI_PROXY" && break
                        tui_panel 'Invalid proxy' 'Proxy URL must use http://, https://, or socks5h:// with a host and port. Do not include credentials.'
                    done
                    ;;
                Back) continue 2;;
            esac
        done
        root=$(tui_container_root) || return 1
        if [[ -n $TUI_RELEASE_IMAGE ]]; then
            TUI_MODE=registry TUI_SOURCE=$TUI_RELEASE_IMAGE
            TUI_EXPECTED=${TUI_RELEASE_IMAGE##*@}
            TUI_IMAGE=$TUI_RELEASE_IMAGE
        elif tui_local_source_valid "$root"; then
            TUI_MODE=build TUI_SOURCE=$root
            TUI_CONTEXT=$root
            tui_default_image
            tui_panel 'Acquisition selected' 'Building from the detected local CHETOR source tree.'
        elif [[ -n $TUI_SOURCE_TEMP && -f $TUI_CONTEXT/Containerfile ]]; then
            TUI_MODE=build TUI_SOURCE=$TUI_CONTEXT
            tui_default_image
            tui_panel 'Source verified' "ousioo/chetor main at $TUI_SOURCE_COMMIT. Build uses this verified checkout."
        else
            command -v git >/dev/null 2>&1 || { tui_panel 'Source unavailable' 'git is required to acquire verified CHETOR source.'; return 4; }
            TUI_SOURCE_TEMP=$(umask 077; mktemp -d "${TMPDIR:-/tmp}/chetor-source-checkout.XXXXXXXX") || {
                tui_panel 'Source unavailable' 'Cannot create private source staging directory.'; return 1;
            }
            TUI_CONTEXT=$TUI_SOURCE_TEMP/chetor
            tui_screen 'Verified source acquisition' 'Fetching public ousioo/chetor main over HTTPS and verifying its Git revision.'
            if ! acquire_git_source "$TUI_PROXY" "$TUI_CONTEXT"; then
                tui_install_cleanup_secrets
                return 1
            fi
            TUI_SOURCE_COMMIT=$INSTALLER_SOURCE_COMMIT
            TUI_MODE=build TUI_SOURCE=$TUI_CONTEXT
            TUI_VERSION=''
            tui_default_image
            tui_panel 'Source verified' "ousioo/chetor main at $TUI_SOURCE_COMMIT. Build uses this verified checkout."
        fi
        return 0
    done
}
tui_admin_screen() {
    local password confirmation result
    while :; do
        tui_prompt 'Installation credentials' 'Administrator password' '' yes 'Username: admin. Use 12–1024 characters.' || return $?
        password=$TUI_REPLY
        if [[ ${#password} -lt 12 || ${#password} -gt 1024 || $password == *$'\n'* ]]; then
            unset password
            tui_panel 'Invalid password' 'Password must be 12–1024 characters.'
            continue
        fi
        tui_prompt 'Installation credentials' 'Confirm administrator password' '' yes 'Input remains hidden.' || { result=$?; unset password; return "$result"; }
        confirmation=$TUI_REPLY
        if [[ $password == "$confirmation" ]]; then
            TUI_USERNAME=admin TUI_PASSWORD=$password
            unset password confirmation
            return 0
        fi
        unset password confirmation
        tui_panel 'Password mismatch' 'Passwords did not match. Enter them again.'
    done
}
tui_install_wizard() {
    local result step=1 preflight_error
    TUI_PORT=28780 TUI_USERNAME=admin TUI_PASSWORD='' TUI_STORAGE=${HOME:-/}/.local/share/chetor
    TUI_CONTEXT=$(tui_container_root) || return 1
    TUI_NAME=chetor TUI_STARTUP=now
    TUI_PROXY='' TUI_PROXY_AUTH=''
    TUI_MODE='' TUI_SOURCE='' TUI_EXPECTED='' TUI_RELEASE_IMAGE=''
    TUI_MENU_BODY=''
    tui_default_image
    TUI_RUNTIME=''
    INSTALLER_DETECTED_RUNTIME=''; INSTALLER_DETECTED_PRIVILEGE=''; INSTALLER_RUNTIME_ERROR=''
    if installer_detect_runtime 2>/dev/null; then
        TUI_RUNTIME=${INSTALLER_DETECTED_RUNTIME:-podman-rootless}
    else
        TUI_RUNTIME_ERROR=${INSTALLER_RUNTIME_ERROR:-'Rootless Podman detection failed.'}
        tui_panel 'Installation requirements unavailable' "$TUI_RUNTIME_ERROR"
        tui_choose 'Installation requirements unavailable' 'System diagnostics' 'Back' || { tui_install_cleanup_secrets; return 4; }
        if [[ $TUI_CHOICE == 'System diagnostics' ]]; then tui_diagnostics; fi
        tui_install_cleanup_secrets
        return 4
    fi
    while :; do
        case $step in
            1)
                tui_connectivity_screen; result=$?
                if (( result == 0 )); then step=3; continue; fi
                tui_install_cleanup_secrets; return "$result"
                ;;
            3)
                TUI_MENU_BODY="Image: $TUI_IMAGE
Route: $TUI_PROXY
Container: $TUI_NAME | storage: $TUI_STORAGE
Management: 127.0.0.1:$TUI_PORT | username: admin
Startup: after installation | automatic startup: off"
                [[ ${CHETOR_ENABLE_UNVERIFIED_INSTALL:-0} == 1 ]] || TUI_MENU_BODY+=$'\nInstallation execution gate: closed.'
                tui_choose '3/3 Review and install' 'Install' 'Back' 'Cancel'
                TUI_MENU_BODY=''
                result=$?
                if (( result != 0 )); then
                    [[ $TUI_ACTION == back ]] && { step=1; continue; }
                    tui_install_cleanup_secrets; return 4
                fi
                case $TUI_CHOICE in
                    Back) step=2;;
                    Cancel) tui_install_cleanup_secrets; return 4;;
                    Install)
                        if [[ $TUI_MODE == archive ]]; then
                            installer_event RUNNING 'Verifying and importing the selected offline archive.'
                            installer_acquire archive "$TUI_RUNTIME" offline "$TUI_SOURCE" "$TUI_EXPECTED" || { result=$?; TUI_LAST_STATUS=$result; tui_install_cleanup_secrets; return "$result"; }
                        else
                            installer_event RUNNING "Acquiring selected image using $TUI_PROXY."
                            local -a acquire_args=()
                            if [[ $TUI_MODE == registry ]]; then acquire_args=(registry "$TUI_RUNTIME" "$TUI_PROXY" "$TUI_SOURCE" "$TUI_EXPECTED")
                            else acquire_args=(build "$TUI_RUNTIME" "$TUI_PROXY" "$TUI_CONTEXT" "$TUI_IMAGE"); fi
                            [[ $TUI_PROXY_AUTH != yes ]] || acquire_args+=(--proxy-auth)
                            installer_acquire "${acquire_args[@]}"
                            result=$?
                            (( result == 0 )) || { TUI_LAST_STATUS=$result; tui_install_cleanup_secrets; return "$result"; }
                        fi
                        if [[ ${CHETOR_ENABLE_UNVERIFIED_INSTALL:-0} != 1 ]]; then
                            tui_panel 'Candidate ready; installation gated' 'Image acquisition completed. Installation remains disabled until candidate image and gateway initialization are verified.'
                            TUI_LAST_STATUS=4
                            tui_install_cleanup_secrets
                            return 4
                        fi
                        if installer_install_preflight "$TUI_RUNTIME" "$TUI_NAME" "$TUI_STORAGE" "$TUI_PORT"; then
                            :
                        else
                            preflight_error=${INSTALLER_PREFLIGHT_ERROR:-'Installation preflight failed.'}
                            tui_panel 'Installation unavailable' "$preflight_error"
                            TUI_LAST_STATUS=4
                            tui_install_cleanup_secrets
                            return 4
                        fi
                        tui_admin_screen || { result=$?; TUI_LAST_STATUS=$result; tui_install_cleanup_secrets; return "$result"; }
                        tui_confirm '3/3 Confirm installation' "Install CHETOR on host loopback only at 127.0.0.1:$TUI_PORT?" || continue
                        installer_event RUNNING 'Starting the selected installation operation.'
                        installer_install "$TUI_IMAGE" "$TUI_RUNTIME" "$TUI_PORT" "$TUI_STORAGE" "$TUI_USERNAME" "$TUI_PASSWORD" "$TUI_STARTUP" "$TUI_NAME"
                        result=$?
                        (( result == 3 )) || TUI_LAST_STATUS=$result
                        tui_install_cleanup_secrets
                        return "$result"
                        ;;
                esac
                ;;
        esac
    done
}
tui_install_cleanup_secrets() {
    TUI_PASSWORD='' TUI_PROXY_PASS='' TUI_PROXY_AUTH=''
    ACQUIRE_PROXY_USER='' ACQUIRE_PROXY_PASS=''
    unset ACQUIRE_PROXY_USER ACQUIRE_PROXY_PASS
    if [[ -n $TUI_SOURCE_TEMP ]]; then rm -rf -- "$TUI_SOURCE_TEMP"; TUI_SOURCE_TEMP=''; fi
    TUI_MENU_BODY=''
}
tui_update_workflow() {
    local image name result
    tui_prompt 'Update image' 'Image must already exist locally' '' || return $?
    image=$TUI_REPLY
    tui_prompt 'Installation name' 'Installer-owned container name, for example chetor-main' 'chetor-main' || return $?
    name=$TUI_REPLY
    tui_panel 'Review update' "$(printf 'Image: %s\nInstallation: %s\nPersistent storage will be preserved.' "$image" "$name")"
    tui_confirm 'Confirm update' 'The installer will verify ownership and lifecycle safety before changing the container.' || return $?
    installer_event RUNNING 'Checking and updating selected installation.'
    installer_update "$image" podman-rootless "$name"
    result=$?
    (( result == 3 )) || TUI_LAST_STATUS=$result
    return "$result"
}
tui_rollback_workflow() {
    local name storage result
    tui_prompt 'Rollback installation' 'Installer-owned container name' 'chetor-main' || return $?
    name=$TUI_REPLY
    tui_prompt 'Persistent storage' 'Existing installation storage path' "${HOME:-/}/.local/share/chetor" || return $?
    storage=$TUI_REPLY
    tui_confirm 'Confirm rollback' "$(printf 'Installation: %s\nStorage: %s\nThe installer will verify ownership and a recorded previous image.' "$name" "$storage")" || return $?
    installer_event RUNNING 'Checking rollback image and installation ownership.'
    installer_rollback podman-rootless "$name" "$storage"
    result=$?
    (( result == 3 )) || TUI_LAST_STATUS=$result
    return "$result"
}
tui_diagnostics() {
    local result output
    installer_event RUNNING 'Collecting read-only system diagnostics.'
    if output=$(installer_doctor 2>&1); then
        tui_screen 'System diagnostics' "$output" 'Press Enter to return.'
        if [[ $TUI_INTERACTIVE == yes ]]; then tui_prompt 'System diagnostics' 'Press Enter to return.' '' || true; fi
        TUI_LAST_STATUS=0
    else
        result=$?
        tui_screen 'Diagnostics unavailable' "$output" 'Press Enter to return.'
        if [[ $TUI_INTERACTIVE == yes ]]; then tui_prompt 'Diagnostics unavailable' 'Press Enter to return.' '' || true; fi
        TUI_LAST_STATUS=$result
        return "$result"
    fi
}
tui_info_menu() {
    local result
    while :; do
        if tui_choose 'CHETOR information' 'Project status' 'System diagnostics' 'Update installation' 'Roll back installation' 'Uninstall' 'Back'; then result=0; else result=$?; fi
        if (( result != 0 )); then [[ $TUI_ACTION == cancel || $TUI_ACTION == back ]] && return 0; continue; fi
        case $TUI_CHOICE in
            'Project status')
                tui_screen 'About CHETOR' 'CHETOR tests Tor bridges, circuits and configured destination access. Container installation is experimental; image acquisition is available, while installation execution remains explicitly gated pending live image and gateway verification.' 'Press Enter to return.'
                [[ $TUI_INTERACTIVE != yes ]] || tui_prompt 'About CHETOR' 'Press Enter to return.' '' || true
                ;;
            'System diagnostics') tui_diagnostics || true;;
            'Update installation') tui_update_workflow || true;;
            'Roll back installation') tui_rollback_workflow || true;;
            Uninstall) tui_uninstall || true;;
            Back) return 0;;
        esac
        (( TUI_ABORT == 0 )) || return 0
    done
}
tui_uninstall() {
    local name storage unit
    tui_prompt 'Uninstall' 'Installer-owned container name' 'chetor-main' || return $?
    name=$TUI_REPLY
    tui_prompt 'Persistent storage' 'Existing storage path; data will be preserved' "${HOME:-/}/.local/share/chetor" || return $?
    storage=$TUI_REPLY
    tui_prompt 'Quadlet unit' 'Owned unit path, or empty for manual/now startup' '' || return $?
    unit=$TUI_REPLY
    tui_confirm 'Review uninstall' "Container: $name
Unit: ${unit:-none}
Storage: $storage
Storage and images will be preserved." || return $?
    installer_event RUNNING 'Checking ownership before uninstall.'
    if installer_uninstall podman-rootless "$name" "$storage" "$unit"; then TUI_LAST_STATUS=0
    else
        local result=$?
        (( result == 3 )) || TUI_LAST_STATUS=$result
        return "$result"
    fi
}
tui_run() (
    tui_run_impl
)
tui_run_impl() {
    local result selection
    installer_event() { tui_screen "$1" "$2"; }
    installer_confirm() { return 0; }
    installer_password_confirm() { return 0; }
    tui_prepare
    TUI_LAST_STATUS=0
    trap 'tui_signal 130' INT
    trap 'tui_signal 143' TERM
    trap 'tui_signal 129' HUP
    trap 'tui_install_cleanup_secrets; tui_restore_terminal' EXIT
    while :; do
        if tui_choose 'Welcome to CHETOR' 'Start' 'Info' 'Exit'; then result=0; else result=$?; fi
        if (( result != 0 )); then [[ $TUI_ACTION == cancel ]] && break; continue; fi
        selection=$TUI_CHOICE
        case $selection in
            Start) tui_install_wizard || true;;
            Info) tui_info_menu || true;;
            Exit) break;;
        esac
        (( TUI_ABORT == 0 )) || break
    done
    tui_restore_terminal
    trap - INT TERM HUP EXIT
    return "$TUI_LAST_STATUS"
}
