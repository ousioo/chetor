#!/usr/bin/env bash
# Standalone CHETOR bootstrap. Installer modules below stay mirrored from scripts/installer/.
set -u
INSTALLER_ROOT=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
# BEGIN BUNDLED OPERATIONS
#!/usr/bin/env bash
# CHETOR installer core. Functions are sourceable for isolated tests.
set -u

installer_event() { printf '%s: %s\n' "$1" "$2"; }
installer_error() { installer_event ERROR "$1" >&2; return 1; }
INSTALLER_DETECTED_RUNTIME=''
INSTALLER_DETECTED_PRIVILEGE=''
INSTALLER_RUNTIME_ERROR=''
INSTALLER_CONNECTIVITY_ERROR=''
INSTALLER_CONNECTIVITY_SOURCE=''
installer_detect_runtime() {
    local rootless
    INSTALLER_DETECTED_RUNTIME=''
    INSTALLER_DETECTED_PRIVILEGE=''
    INSTALLER_RUNTIME_ERROR=''
    if ! command -v podman >/dev/null 2>&1; then
        INSTALLER_RUNTIME_ERROR='Podman is not installed.'
        return 4
    fi
    if ! command -v timeout >/dev/null 2>&1; then
        INSTALLER_RUNTIME_ERROR='Required timeout command is unavailable.'
        return 4
    fi
    if [[ -n ${CONTAINER_HOST:-} || -n ${CONTAINER_CONNECTION:-} ]]; then
        INSTALLER_RUNTIME_ERROR='Remote Podman is configured; only local rootless Podman is supported.'
        return 4
    fi
    if ! rootless=$(timeout --kill-after=2s 5s podman info --format '{{.Host.Security.Rootless}}' 2>/dev/null); then
        INSTALLER_RUNTIME_ERROR='Podman is installed but its local runtime is unavailable to this user.'
        return 4
    fi
    if [[ $rootless != true ]]; then
        INSTALLER_RUNTIME_ERROR='Podman is available only in rootful mode; rootless mode is required.'
        return 4
    fi
    INSTALLER_DETECTED_RUNTIME=podman-rootless
    INSTALLER_DETECTED_PRIVILEGE=rootless
}
installer_test_connectivity() {
    [[ $# == 2 ]] || { installer_error 'Usage: installer_test_connectivity PROXY URL'; return 2; }
    INSTALLER_CONNECTIVITY_ERROR=''
    if [[ $1 == offline ]]; then return 0; fi
    acquire_connectivity "$1" "$2"
}
installer_confirm() {
    local prompt=$1 answer
    IFS= read -r -p "$prompt" answer || return 3
    [[ $answer == y || $answer == Y ]] || return 3
}
installer_password_confirm() {
    local password=$1 confirm
    IFS= read -r -s -p 'Web password confirmation: ' confirm || { printf '\n'; return 1; }
    printf '\n'
    [[ $password == "$confirm" ]] || { unset confirm; return 1; }
    unset confirm
}

valid_port() {
    [[ ${1-} =~ ^[0-9]{1,5}$ ]] || return 1
    (( 10#$1 >= 1 && 10#$1 <= 65535 ))
}
valid_username() { [[ ${1-} =~ ^[a-zA-Z0-9._-]{1,64}$ ]]; }
installer_valid_cpus() {
    [[ ${1-} =~ ^([0-9]+([.][0-9]{1,2})?)$ ]] && awk -v value="$1" 'BEGIN { exit !(value > 0 && value <= 128) }'
}
installer_valid_memory() {
    [[ ${1-} =~ ^[1-9][0-9]{0,5}[mMgGtT]$ ]] || return 1
    awk -v value="${1%?}" -v unit="${1: -1}" 'BEGIN {
        unit=tolower(unit)
        if (unit=="t") factor=1099511627776
        else if (unit=="g") factor=1073741824
        else factor=1048576
        bytes=value*factor
        exit !(bytes >= 134217728 && bytes <= 1099511627776)
    }'
}
valid_runtime() {
    case ${1-} in podman-rootless|podman-rootful|docker-rootless|docker-rootful) return 0;; *) return 1;; esac
}
valid_proxy() {
    # Proxy credentials are collected interactively; URLs never contain secrets.
    case ${1-} in
        http://*|https://*|socks5h://*) ;;
        *) return 1;;
    esac
    local authority=${1#*://} host port
    [[ $authority != *'@'* && $authority != *'/'* && $authority != *'?'* && $authority != *'#'* ]] || return 1
    if [[ $authority =~ ^\[([0-9a-fA-F:]+)\]:([0-9]+)$ ]]; then
        host=${BASH_REMATCH[1]}; port=${BASH_REMATCH[2]}
    elif [[ $authority =~ ^([a-zA-Z0-9.-]+):([0-9]+)$ ]]; then
        host=${BASH_REMATCH[1]}; port=${BASH_REMATCH[2]}
    else
        return 1
    fi
    [[ -n $host ]] && valid_port "$port"
}

# Acquisition is independent of installation. Proxy credentials stay out of URLs and logs.
# Runtime commands are bounded and their output is suppressed to avoid leaking URLs.
ACQUIRE_PROXY_USER=''
ACQUIRE_PROXY_PASS=''

acquire_read_proxy_credentials() {
    local username password
    [[ -r /dev/tty ]] || { installer_error 'Authenticated proxy requires an interactive terminal.'; return 1; }
    printf 'Proxy username: ' >/dev/tty
    IFS= read -r username </dev/tty || return 1
    printf 'Proxy password: ' >/dev/tty
    IFS= read -r -s password </dev/tty || return 1
    printf '\n' >/dev/tty
    [[ -n $username && -n $password && $username != *$'\n'* && $password != *$'\n'* &&
        $username != *$'\r'* && $password != *$'\r'* ]] || {
        unset username password
        installer_error 'Proxy username and password must be non-empty single-line values.'
        return 1
    }
    ACQUIRE_PROXY_USER=$username
    ACQUIRE_PROXY_PASS=$password
    unset username password
}

acquire_proxy_url() {
    local proxy=$1 user=$ACQUIRE_PROXY_USER pass=$ACQUIRE_PROXY_PASS authority scheme safe_user safe_pass
    [[ -n $user && -n $pass ]] || { REPLY=$proxy; return 0; }
    scheme=${proxy%%://*}
    authority=${proxy#*://}
    _url_encode() {
        local value=$1 out='' char encoded i
        for ((i=0; i<${#value}; i++)); do
            char=${value:i:1}
            case $char in
                [a-zA-Z0-9.~_-]) out+=$char ;;
                *) printf -v encoded '%%%02X' "'${char}"; out+=$encoded ;;
            esac
        done
        REPLY=$out
    }
    _url_encode "$user"; safe_user=$REPLY
    _url_encode "$pass"; safe_pass=$REPLY
    unset -f _url_encode
    REPLY="$scheme://$safe_user:$safe_pass@$authority"
}

acquire_proxy_config() {
    local auth=$ACQUIRE_PROXY_USER:$ACQUIRE_PROXY_PASS escaped file
    auth=${auth//\\/\\\\}
    auth=${auth//\"/\\\"}
    file=$(umask 077; mktemp "${TMPDIR:-/tmp}/chetor-proxy.XXXXXXXX") || return 1
    if ! printf 'proxy-user = "%s"\nproxy-anyauth\n' "$auth" >"$file"; then
        rm -f -- "$file"
        return 1
    fi
    REPLY=$file
}

acquire_command() {
    local proxy=$1; shift
    local transport_proxy=$proxy
    [[ $proxy == direct ]] || {
        transport_proxy=${proxy/#socks5h:/socks5:}
        acquire_proxy_url "$transport_proxy"
        transport_proxy=$REPLY
    }
    (
        unset HTTP_PROXY HTTPS_PROXY ALL_PROXY NO_PROXY http_proxy https_proxy all_proxy no_proxy
        if [[ $proxy != direct ]]; then
            export HTTP_PROXY=$transport_proxy HTTPS_PROXY=$transport_proxy ALL_PROXY=$transport_proxy NO_PROXY=
            export http_proxy=$transport_proxy https_proxy=$transport_proxy all_proxy=$transport_proxy no_proxy=
        fi
        timeout --kill-after=5s 600s "$@" >/dev/null 2>&1
    )
}

# Keep Podman's native pull renderer attached to the terminal. It owns layer
# progress and byte counts; never synthesize progress or repaint the TUI here.
acquire_pull_command() {
    local proxy=$1; shift
    local transport_proxy=$proxy
    [[ $proxy == direct ]] || {
        transport_proxy=${proxy/#socks5h:/socks5:}
        acquire_proxy_url "$transport_proxy"
        transport_proxy=$REPLY
    }
    (
        unset HTTP_PROXY HTTPS_PROXY ALL_PROXY NO_PROXY http_proxy https_proxy all_proxy no_proxy
        if [[ $proxy != direct ]]; then
            export HTTP_PROXY=$transport_proxy HTTPS_PROXY=$transport_proxy ALL_PROXY=$transport_proxy NO_PROXY=
            export http_proxy=$transport_proxy https_proxy=$transport_proxy all_proxy=$transport_proxy no_proxy=
        fi
        timeout --foreground --kill-after=5s 600s "$@"
    )
}

acquire_output() {
    local proxy=$1; shift
    local transport_proxy=$proxy
    [[ $proxy == direct ]] || {
        transport_proxy=${proxy/#socks5h:/socks5:}
        acquire_proxy_url "$transport_proxy"
        transport_proxy=$REPLY
    }
    (
        unset HTTP_PROXY HTTPS_PROXY ALL_PROXY NO_PROXY http_proxy https_proxy all_proxy no_proxy
        if [[ $proxy != direct ]]; then
            export HTTP_PROXY=$transport_proxy HTTPS_PROXY=$transport_proxy ALL_PROXY=$transport_proxy NO_PROXY=
            export http_proxy=$transport_proxy https_proxy=$transport_proxy all_proxy=$transport_proxy no_proxy=
        fi
        timeout --kill-after=5s 600s "$@" 2>/dev/null
    )
}

acquire_git_output() (
    export GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null GIT_TERMINAL_PROMPT=0
    acquire_output "$@"
)
acquire_git_command() {
    GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null GIT_TERMINAL_PROMPT=0 acquire_command "$@"
}

acquire_git_source() {
    [[ $# == 2 ]] || { installer_error 'Usage: acquire_git_source CONNECTIVITY DESTINATION'; return 2; }
    local proxy=$1 destination=$2 ref expected actual origin
    local repository=https://github.com/ousioo/chetor.git
    [[ $proxy == direct || $proxy == offline ]] || valid_proxy "$proxy" || { installer_error 'Invalid source proxy.'; return 2; }
    [[ $proxy != offline ]] || { installer_error 'Public source acquisition requires connectivity.'; return 1; }
    [[ $destination == /* && $destination != / && ! -e $destination && ! -L $destination ]] || {
        installer_error 'Source destination must be an unused absolute path.'; return 2;
    }
    command -v git >/dev/null 2>&1 || { installer_error 'git is required for public source acquisition.'; return 1; }
    ref=$(acquire_git_output "$proxy" git ls-remote --exit-code "$repository" refs/heads/main) || {
        installer_error 'Cannot verify the public CHETOR main revision.'; return 1;
    }
    read -r expected _ <<< "$ref"
    [[ $expected =~ ^([a-f0-9]{40}|[a-f0-9]{64})$ ]] || { installer_error 'Public CHETOR revision is invalid.'; return 1; }
    if ! acquire_git_command "$proxy" git clone --quiet --depth 1 --branch main --single-branch "$repository" "$destination"; then
        [[ ! -e $destination ]] || rm -rf -- "$destination"
        installer_error 'Public CHETOR source clone failed.'; return 1
    fi
    actual=$(GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null git -C "$destination" rev-parse HEAD 2>/dev/null) || actual=''
    origin=$(GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null git -C "$destination" remote get-url origin 2>/dev/null) || origin=''
    if [[ $actual != "$expected" || $origin != "$repository" ]] || \
        ! GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null git -C "$destination" cat-file -e "$expected^{commit}" 2>/dev/null || \
        ! GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null git -C "$destination" fsck --connectivity-only --no-reflogs "$expected" >/dev/null 2>&1 || \
        [[ ! -f $destination/Containerfile || ! -f $destination/Cargo.lock || ! -f $destination/src/main.rs ||
            ! -f $destination/web/index.html || ! -f $destination/install.sh ||
            ! -f $destination/scripts/check-installer-bundle.py ]]; then
        rm -rf -- "$destination"
        installer_error 'Public CHETOR source integrity or layout verification failed.'; return 1
    fi
    if ! python3 "$destination/scripts/check-installer-bundle.py" >/dev/null 2>&1; then
        rm -rf -- "$destination"
        installer_error 'Public CHETOR installer bundle is inconsistent.'; return 1
    fi
    INSTALLER_SOURCE_COMMIT=$actual
    installer_event INFO "Verified public CHETOR source revision $actual."
}

acquire_connectivity() {
    local proxy=$1 url=$2 status config=''
    INSTALLER_CONNECTIVITY_ERROR=''
    local -a args=(-q --silent --show-error --output /dev/null --write-out '%{http_code}'
        --connect-timeout 15 --max-time 30 --noproxy '')
    if [[ $proxy == direct ]]; then
        args+=(--proxy '')
    else
        valid_proxy "$proxy" || { installer_error 'Invalid proxy address.'; return 1; }
        args+=(--proxy "$proxy")
    fi
    if [[ -n $ACQUIRE_PROXY_USER ]]; then
        acquire_proxy_config || { installer_error 'Cannot prepare private proxy authentication configuration.'; return 1; }
        config=$REPLY
        args+=(--config "$config")
    fi
    local curl_status
    if status=$(env -u HTTP_PROXY -u HTTPS_PROXY -u ALL_PROXY -u NO_PROXY -u http_proxy -u https_proxy -u all_proxy -u no_proxy \
        curl "${args[@]}" "$url" 2>/dev/null); then curl_status=0; else curl_status=$?; fi
    [[ -z $config ]] || rm -f -- "$config"
    if (( curl_status != 0 )); then
        case $curl_status in
            5|6) INSTALLER_CONNECTIVITY_ERROR='Proxy or host name could not be resolved.';;
            7) INSTALLER_CONNECTIVITY_ERROR='Connection was refused by the selected route.';;
            28) INSTALLER_CONNECTIVITY_ERROR='Connection timed out using the selected route.';;
            35|60) INSTALLER_CONNECTIVITY_ERROR='TLS verification failed using the selected route.';;
            *) INSTALLER_CONNECTIVITY_ERROR="Connectivity request failed (curl exit $curl_status).";;
        esac
        installer_error "$INSTALLER_CONNECTIVITY_ERROR"; return 1
    fi
    if [[ $status == 407 && $proxy != direct && -z $ACQUIRE_PROXY_USER ]]; then
        acquire_read_proxy_credentials || return 1
        acquire_connectivity "$proxy" "$url"
        return $?
    fi
    [[ $status =~ ^[23][0-9][0-9]$ || $status == 401 ]] || {
        INSTALLER_CONNECTIVITY_ERROR="Upstream returned HTTP ${status:-unknown}."
        installer_error "$INSTALLER_CONNECTIVITY_ERROR"; return 1;
    }
}

# Resolve a public GHCR tag through the registry's authenticated manifest API.
# The returned digest is immutable and is used for the subsequent image pull.
acquire_curl_failure_reason() {
    case ${1-} in
        5|6) REPLY='proxy or hostname could not be resolved';;
        7) REPLY='connection was refused';;
        28) REPLY='connection timed out';;
        35|60) REPLY='TLS verification failed';;
        *) REPLY="request failed (curl exit ${1:-unknown})";;
    esac
}
acquire_registry_digest() {
    [[ $# == 2 ]] || { installer_error 'Usage: acquire_registry_digest CONNECTIVITY IMAGE_TAG'; return 2; }
    local proxy=$1 image_tag=$2 token_response token_json token headers status digest config='' curl_status version manifest_url
    INSTALLER_CONNECTIVITY_ERROR=''
    INSTALLER_CONNECTIVITY_SOURCE=''
    version=${CHETOR_RELEASE_VERSION:-${TUI_INSTALLER_VERSION:-}}
    [[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+-alpha\.[0-9]+$ && $image_tag == "ghcr.io/ousioo/chetor:$version" ]] || {
        installer_error 'Release metadata must use this installer’s exact pinned version tag.'; return 2;
    }
    manifest_url="https://ghcr.io/v2/ousioo/chetor/manifests/$version"
    [[ $proxy == direct || $proxy == offline ]] || valid_proxy "$proxy" || { installer_error 'Invalid release metadata proxy.'; return 2; }
    [[ $proxy != offline ]] || { installer_error 'Release metadata requires registry connectivity.'; return 1; }
    if token_response=$(acquire_output "$proxy" curl --silent --show-error --connect-timeout 15 --max-time 30 \
        --get --data-urlencode 'service=ghcr.io' --data-urlencode 'scope=repository:ousioo/chetor:pull' \
        --write-out $'\n%{http_code}' https://ghcr.io/token); then
        curl_status=0
    else curl_status=$?; fi
    if (( curl_status != 0 )); then
        acquire_curl_failure_reason "$curl_status"
        INSTALLER_CONNECTIVITY_SOURCE=https://ghcr.io/token
        INSTALLER_CONNECTIVITY_ERROR="GHCR token service $REPLY."
        installer_error "$INSTALLER_CONNECTIVITY_ERROR"; return 1
    fi
    status=${token_response##*$'\n'}
    token_json=${token_response%$'\n'*}
    unset token_response
    [[ $status == 200 ]] || { INSTALLER_CONNECTIVITY_SOURCE=https://ghcr.io/token; INSTALLER_CONNECTIVITY_ERROR="GHCR token service returned HTTP ${status:-unknown}."; installer_error "$INSTALLER_CONNECTIVITY_ERROR"; return 1; }
    token=$(printf '%s' "$token_json" | sed -n 's/.*"token"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p')
    [[ -n $token ]] || token=$(printf '%s' "$token_json" | sed -n 's/.*"access_token"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p')
    unset token_json
    [[ $token =~ ^[A-Za-z0-9._~-]+$ ]] || { INSTALLER_CONNECTIVITY_SOURCE=https://ghcr.io/token; unset token; installer_error 'GHCR returned invalid release metadata.'; return 1; }
    config=$(umask 077; mktemp "${TMPDIR:-/tmp}/chetor-ghcr-auth.XXXXXXXX") || { INSTALLER_CONNECTIVITY_SOURCE=https://ghcr.io/token; unset token; installer_error 'Cannot create private GHCR authorization file.'; return 1; }
    if ! printf 'header = "Authorization: Bearer %s"\n' "$token" >"$config"; then
        rm -f -- "$config"; INSTALLER_CONNECTIVITY_SOURCE=https://ghcr.io/token; unset token; installer_error 'Cannot prepare GHCR authorization.'; return 1;
    fi
    unset token
    if headers=$(acquire_output "$proxy" curl --silent --show-error --connect-timeout 15 --max-time 30 \
        --config "$config" --head --dump-header - --output /dev/null --write-out $'\n%{http_code}' \
        -H 'Accept: application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.v2+json, application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.list.v2+json' \
        "$manifest_url"); then curl_status=0; status=${headers##*$'\n'}; else curl_status=$?; status=000; fi
    rm -f -- "$config"
    digest=$(printf '%s\n' "$headers" | sed -n 's/^[Dd]ocker-[Cc]ontent-[Dd]igest:[[:space:]]*\(sha256:[a-f0-9]\{64\}\).*/\1/p' | tail -n 1)
    if (( curl_status != 0 )); then
        acquire_curl_failure_reason "$curl_status"
        INSTALLER_CONNECTIVITY_SOURCE=$manifest_url
        INSTALLER_CONNECTIVITY_ERROR="GHCR manifest request $REPLY."
        installer_error "$INSTALLER_CONNECTIVITY_ERROR"; return 1
    fi
    [[ $status == 200 && $digest =~ ^sha256:[a-f0-9]{64}$ ]] || {
        INSTALLER_CONNECTIVITY_SOURCE=$manifest_url
        INSTALLER_CONNECTIVITY_ERROR="Cannot verify the public GHCR $version manifest digest (HTTP ${status:-unknown})."
        installer_error "$INSTALLER_CONNECTIVITY_ERROR"; return 1;
    }
    REPLY=$digest
}

installer_verify_release_image() {
    [[ $# == 3 ]] || { installer_error 'Usage: installer_verify_release_image RUNTIME IMAGE VERSION'; return 2; }
    local runtime=$1 image=$2 version=$3 actual
    [[ $runtime == podman && $image =~ ^ghcr\.io/ousioo/chetor@sha256:[a-f0-9]{64}$ && $version =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[A-Za-z0-9.-]+)?$ ]] || {
        installer_error 'Invalid immutable CHETOR release image metadata.'; return 2;
    }
    timeout --kill-after=5s 30s "$runtime" image exists "$image" >/dev/null 2>&1 || {
        installer_error 'The exact CHETOR release digest is not present locally.'; return 1;
    }
    actual=$(timeout --kill-after=5s 30s "$runtime" image inspect --format '{{ index .Labels "org.opencontainers.image.version" }}' "$image" 2>/dev/null) || {
        installer_error 'Cannot inspect the acquired CHETOR release version.'; return 1;
    }
    [[ $actual == "$version" ]] || { installer_error 'Acquired CHETOR image version does not match this installer.'; return 1; }
}

installer_release_image_cached() {
    [[ $# == 4 ]] || return 2
    local runtime=$1 image=$2 digest=$3 version=$4 actual
    [[ $runtime == podman && $digest =~ ^sha256:[a-f0-9]{64}$ &&
        $image == "ghcr.io/ousioo/chetor@$digest" &&
        $version =~ ^[0-9]+\.[0-9]+\.[0-9]+-alpha\.[0-9]+$ ]] || return 2
    # Podman may report RepoTags as null for digest-only images. Ask Podman to
    # resolve the immutable repository@digest reference directly instead.
    timeout --kill-after=5s 30s "$runtime" image exists "$image" >/dev/null 2>&1 || return 1
    actual=$(timeout --kill-after=5s 30s "$runtime" image inspect --format '{{ index .Labels "org.opencontainers.image.version" }}' "$image" 2>/dev/null) || return 1
    [[ $actual == "$version" ]] || return 2
}

acquire_retry() {
    local attempt status
    for attempt in 1 2 3; do
        if acquire_pull_command "$@"; then return 0; else status=$?; fi
        case $status in 130|143|124) return "$status";; esac
        printf 'WARN: Acquisition attempt %s failed; retrying.\n' "$attempt" >&2
    done
    installer_error 'Acquisition failed or timed out after three attempts.'
}

acquire_build() {
    local proxy=$1 runtime=$2 source=$3 target=$4 id_file temp_tag token actual attempt build_proxy=$1
    local -a build_args=(build --http-proxy=true --network slirp4netns:allow_host_loopback=true)
    [[ ${CHETOR_BUILD_NO_CACHE:-0} != 1 ]] || build_args+=(--no-cache)
    # Host loopback is distinct from build-container loopback; use Podman's host gateway alias.
    case $build_proxy in
        http://127.0.0.1:*|https://127.0.0.1:*) build_proxy=${build_proxy/127.0.0.1/host.containers.internal};;
        http://localhost:*|https://localhost:*) build_proxy=${build_proxy/localhost/host.containers.internal};;
        http://\[::1\]:*|https://\[::1\]:*) build_proxy=${build_proxy//\[::1\]/host.containers.internal};;
    esac
    id_file=$(mktemp "${TMPDIR:-/tmp}/chetor-image-id.XXXXXXXX") || { installer_error 'Cannot create private image ID file.'; return 1; }
    token=${id_file##*.}
    temp_tag="localhost/chetor-acquisition:$token"
    for attempt in 1 2 3; do
        rm -f -- "$id_file"
        if acquire_command "$build_proxy" "$runtime" "${build_args[@]}" --iidfile "$id_file" -t "$temp_tag" -f "$source/Containerfile" "$source"; then
            IFS= read -r actual < "$id_file" || actual=''
            if [[ $actual =~ ^sha256:[a-f0-9]{64}$ ]] && \
                timeout --kill-after=5s 30s "$runtime" image inspect "$actual" >/dev/null 2>&1 && \
                timeout --kill-after=5s 30s "$runtime" image tag "$actual" "$target" >/dev/null 2>&1; then
                if timeout --kill-after=5s 30s "$runtime" image inspect "$target" >/dev/null 2>&1; then
                    timeout --kill-after=5s 30s "$runtime" image rm -f "$temp_tag" >/dev/null 2>&1 || true
                    rm -f -- "$id_file"
                    return 0
                fi
                timeout --kill-after=5s 30s "$runtime" image rm -f "$target" >/dev/null 2>&1 || true
            fi
        fi
        timeout --kill-after=5s 30s "$runtime" image rm -f "$temp_tag" >/dev/null 2>&1 || true
        installer_event WARN "Build attempt $attempt failed; temporary build image removed."
    done
    rm -f -- "$id_file"
    installer_error 'Build failed or produced an invalid image after three attempts.'
}

acquire_runtime() {
    local selection=$1 actual rootless
    valid_runtime "$selection" || { installer_error 'Invalid runtime selection.'; return 1; }
    actual=${selection%%-*}
    command -v "$actual" >/dev/null 2>&1 || { installer_error 'Selected runtime is not installed.'; return 1; }
    command -v timeout >/dev/null 2>&1 || { installer_error 'timeout is required.'; return 1; }
    # Remote Podman and daemon-managed Docker proxy settings cannot be guaranteed.
    if [[ $actual == podman ]]; then
        [[ -z ${CONTAINER_HOST:-} && -z ${CONTAINER_CONNECTION:-} ]] || { installer_error 'Remote Podman is unsupported.'; return 1; }
        rootless=$(timeout --kill-after=5s 15s podman info --format '{{.Host.Security.Rootless}}' 2>/dev/null) || { installer_error 'Cannot inspect Podman runtime.'; return 1; }
    else
        rootless=$(timeout --kill-after=5s 15s docker info --format '{{json .SecurityOptions}}' 2>/dev/null) || { installer_error 'Cannot inspect Docker runtime.'; return 1; }
        if [[ $rootless == *name=rootless* ]]; then rootless=true; else rootless=false; fi
    fi
    case "$selection:$rootless" in
        *-rootless:true|*-rootful:false) ;;
        *) installer_error 'Selected runtime privilege mode does not match the active runtime.'; return 1;;
    esac
}

acquire_image_impl() {
    # Arguments: mode, runtime selection, connectivity, source, expected SHA256/image ID.
    [[ $# == 5 ]] || { installer_error 'Invalid acquisition arguments.'; return 1; }
    local mode=$1 selection=$2 proxy=$3 source=$4 expected=$5 runtime=${2%%-*} actual registry id_file
    [[ $selection == podman-rootless ]] || { installer_error 'Acquisition is restricted to rootless Podman until other runtimes are verified.'; return 1; }
    acquire_runtime "$selection" || return 1
    [[ $proxy == direct || $proxy == offline ]] || valid_proxy "$proxy" || { installer_error 'Invalid proxy address.'; return 1; }
    case $mode in
        registry)
            [[ $proxy != offline ]] || { installer_error 'Registry acquisition requires connectivity.'; return 1; }
            [[ $source =~ ^([a-zA-Z0-9.-]+(:[0-9]+)?)/[a-zA-Z0-9._/-]+@sha256:([a-f0-9]{64})$ ]] || { installer_error 'Registry source must include an explicit registry and immutable SHA256 digest.'; return 1; }
            [[ $expected == "sha256:${BASH_REMATCH[3]}" ]] || { installer_error 'Registry digest does not match the expected digest.'; return 1; }
            registry=${BASH_REMATCH[1]}
            if [[ $proxy != direct && $runtime != podman ]]; then
                installer_error 'Docker daemon proxy use cannot be guaranteed; refusing proxy acquisition.'; return 1
            fi
            local required_version=''
            if [[ $source == ghcr.io/ousioo/chetor@sha256:* ]]; then
                required_version=${CHETOR_RELEASE_VERSION:-${TUI_INSTALLER_VERSION:-}}
            fi
            if [[ -n $required_version ]]; then
                if installer_release_image_cached "$runtime" "$source" "$expected" "$required_version"; then
                    installer_event INFO 'Reusing locally cached image with matching digest and version.'
                    return 0
                else
                    actual=$?
                    if (( actual == 2 )); then
                        installer_error 'Locally cached image has the trusted digest but an unexpected version label.'; return 1
                    fi
                fi
            fi
            acquire_connectivity "$proxy" "https://$registry/v2/" || return 1
            acquire_retry "$proxy" "$runtime" pull "$source" || return $?
            timeout --kill-after=5s 30s "$runtime" image exists "$source" >/dev/null 2>&1 || {
                installer_error 'Acquired image digest does not match the requested reference.'; return 1;
            }
            [[ -z $required_version ]] || installer_verify_release_image "$runtime" "$source" "$required_version" || return 1
            ;;
        archive)
            [[ $proxy == offline ]] || { installer_error 'Archive import requires offline mode.'; return 1; }
            [[ $expected =~ ^[a-f0-9]{64}$ && -f $source && -r $source ]] || { installer_error 'Readable archive and expected SHA256 are required.'; return 1; }
            actual=$(sha256sum -- "$source") || { installer_error 'Cannot hash archive.'; return 1; }
            [[ ${actual%% *} == "$expected" ]] || { installer_error 'Archive checksum mismatch.'; return 1; }
            acquire_command direct "$runtime" load --input "$source" || { installer_error 'Image import failed or timed out.'; return 1; }
            ;;
        build)
            [[ $proxy == direct ]] || valid_proxy "$proxy" || { installer_error 'Invalid build proxy address.'; return 1; }
            [[ -f $source/Containerfile && $expected =~ ^[a-z0-9][a-z0-9._/-]*:[a-zA-Z0-9._-]+$ ]] || { installer_error 'Build requires a Containerfile directory and a local image tag.'; return 1; }
            if timeout --kill-after=5s 30s "$runtime" image inspect "$expected" >/dev/null 2>&1; then
                installer_error 'Build image tag already exists; choose a different tag.'; return 1
            fi
            acquire_connectivity "$proxy" 'https://archive.torproject.org/' || return 1
            acquire_connectivity "$proxy" 'https://github.com/' || return 1
            acquire_build "$proxy" "$runtime" "$source" "$expected" || return 1
            ;;
        *) installer_error 'Unknown acquisition mode.'; return 1;;
    esac
    installer_event INFO 'Image acquisition completed; installation and runtime verification remain separate.'
}

acquire_image() {
    [[ $# == 5 || $# == 6 ]] || { installer_error 'Invalid acquisition arguments.'; return 1; }
    local mode=$1 selection=$2 proxy=$3 auth=no status
    if [[ $# == 6 ]]; then
        [[ $6 == --proxy-auth ]] || { installer_error 'Unknown acquisition option.'; return 1; }
        auth=yes
    fi
    if [[ $auth == yes ]]; then
        [[ $proxy != direct && $proxy != offline ]] || { installer_error 'Proxy authentication requires a proxy address.'; return 1; }
        if [[ -z ${ACQUIRE_PROXY_USER:-} || -z ${ACQUIRE_PROXY_PASS:-} ]]; then
            ACQUIRE_PROXY_USER=''; ACQUIRE_PROXY_PASS=''
            acquire_read_proxy_credentials || { unset ACQUIRE_PROXY_USER ACQUIRE_PROXY_PASS; return 1; }
        fi
    else
        ACQUIRE_PROXY_USER=''; ACQUIRE_PROXY_PASS=''
    fi
    if acquire_image_impl "$mode" "$selection" "$proxy" "$4" "$5"; then status=0; else status=$?; fi
    unset ACQUIRE_PROXY_USER ACQUIRE_PROXY_PASS
    return "$status"
}

install_runtime() { printf '%s' "${1%%-*}"; }
install_metadata_write() {
    local file=$1 image=$2 runtime=$3 name=$4 port=$5 startup=$6 unit=$7 previous=${8-} cpus=${9-} memory=${10-} temporary
    temporary=$(umask 077; mktemp "${file}.XXXXXXXX") || return 1
    if ! ( umask 077; printf 'version=1\nimage=%s\nprevious_image=%s\nruntime=%s\nname=%s\nport=%s\nstartup=%s\nunit=%s\ncpus=%s\nmemory=%s\n' \
        "$image" "$previous" "$runtime" "$name" "$port" "$startup" "$unit" "$cpus" "$memory" > "$temporary" ) || ! mv -f -- "$temporary" "$file"; then
        rm -f -- "$temporary"
        return 1
    fi
}
install_metadata_read() {
    local file=$1 line key value
    META_IMAGE='' META_PREVIOUS_IMAGE='' META_RUNTIME='' META_NAME='' META_PORT='' META_STARTUP='' META_UNIT='' META_CPUS='' META_MEMORY=''
    [[ -f $file && ! -L $file && -r $file ]] || return 1
    [[ $(stat -c '%a' -- "$file" 2>/dev/null) == 600 ]] || return 1
    while IFS= read -r line || [[ -n $line ]]; do
        [[ $line == *=* ]] || return 1
        key=${line%%=*}; value=${line#*=}
        case $key in
            version) [[ $value == 1 ]] || return 1;;
            image) META_IMAGE=$value;; previous_image) META_PREVIOUS_IMAGE=$value;; runtime) META_RUNTIME=$value;; name) META_NAME=$value;;
            port) META_PORT=$value;; startup) META_STARTUP=$value;; unit) META_UNIT=$value;; cpus) META_CPUS=$value;; memory) META_MEMORY=$value;;
            *) return 1;;
        esac
    done < "$file"
    [[ -n $META_IMAGE && -n $META_RUNTIME && -n $META_NAME ]] && valid_runtime "$META_RUNTIME" &&
        valid_port "$META_PORT" && [[ $META_NAME == chetor || $META_NAME =~ ^chetor-[a-zA-Z0-9_.-]+$ ]] &&
        [[ $META_STARTUP == manual || $META_STARTUP == now || $META_STARTUP == boot ]] &&
        { [[ -z $META_CPUS ]] || installer_valid_cpus "$META_CPUS"; } &&
        { [[ -z $META_MEMORY ]] || installer_valid_memory "$META_MEMORY"; }
}
install_cleanup() {
    local runtime=$1 name=$2 unit=$3 created_unit=$4 created_container=$5
    [[ $created_unit == yes ]] && rm -f -- "$unit"
    [[ $created_container == yes ]] && timeout --kill-after=3s 20s "$runtime" rm -f "$name" >/dev/null 2>&1 || true
}
install_container() {
    # image runtime port storage username password startup
    [[ $# == 7 || $# == 8 || $# == 10 ]] || { installer_error 'Invalid installation arguments.'; return 1; }
    local image=$1 selection=$2 port=$3 storage=$4 username=$5 password=$6 startup=$7 requested_name=${8-} cpus=${9-} memory=${10-}
    local runtime unit unitdir name created_unit=no created_container=no storage_created=no bind confirm metadata_created=no
    local -a resource_args=()
    runtime=$(install_runtime "$selection")
    valid_runtime "$selection" && valid_port "$port" && valid_username "$username" || { installer_error 'Invalid runtime, port or username.'; return 1; }
    acquire_runtime "$selection" || return 1
    [[ $selection == podman-rootless ]] || { installer_error 'Installation is restricted to rootless Podman until other runtime privilege mappings are verified.'; return 1; }
    [[ ${CHETOR_ENABLE_UNVERIFIED_INSTALL:-0} == 1 ]] || { installer_error 'Installation execution is disabled until the production image is verified.'; return 1; }
    timeout --kill-after=3s 30s "$runtime" image exists "$image" >/dev/null 2>&1 || { installer_error 'Image is not present locally; installation never pulls images.'; return 1; }
    [[ $storage == /* && $storage != / && $storage != *$'\n'* && ! -e $storage ]] || { installer_error 'Storage must be a new absolute directory.'; return 1; }
    [[ $password == *$'\n'* || ${#password} -lt 12 || ${#password} -gt 1024 ]] && { installer_error 'Password must be 12–1024 bytes with no newline.'; return 1; }
    case $startup in manual|now|boot) ;; *) installer_error 'Invalid startup policy.'; return 1;; esac
    if [[ -n $cpus ]]; then installer_valid_cpus "$cpus" || { installer_error 'Invalid CPU limit.'; return 1; }; resource_args+=(--cpus "$cpus"); fi
    if [[ -n $memory ]]; then installer_valid_memory "$memory" || { installer_error 'Invalid memory limit.'; return 1; }; resource_args+=(--memory "$memory"); fi
    if [[ $startup == boot && ( -n $cpus || -n $memory ) ]]; then
        installer_error 'User-login startup cannot apply configured resource limits.'; return 1
    fi
    if [[ $startup == boot ]]; then
        command -v systemctl >/dev/null 2>&1 || { installer_error 'systemctl unavailable; boot startup unsupported.'; return 1; }
        systemctl --user is-system-running >/dev/null 2>&1 || { installer_error 'User systemd is not running; boot startup unsupported.'; return 1; }
    fi
    name=${requested_name:-chetor-$(basename -- "$storage")}
    [[ $name == chetor || $name =~ ^chetor-[a-zA-Z0-9_.-]+$ ]] || { installer_error 'Invalid container name.'; return 1; }
    if timeout --kill-after=3s 15s "$runtime" container inspect "$name" >/dev/null 2>&1 || [[ -e $storage ]]; then
        installer_error 'Existing CHETOR container or storage detected; refusing overwrite.'; return 1
    fi
    unit=''; unitdir=''
    if [[ $startup == boot ]]; then
        unitdir=${XDG_CONFIG_HOME:-$HOME/.config}/containers/systemd
        unit=$unitdir/chetor.container
        [[ ! -e $unit ]] || { installer_error 'Existing Quadlet file detected; refusing overwrite.'; return 1; }
    fi
    installer_event INFO "Runtime: $selection; image: $image; storage: $storage; management: 127.0.0.1:$port; startup: $startup; VLESS publication: disabled."
    installer_confirm 'Apply installation? [y/N] ' || { installer_event INFO 'Installation cancelled.'; return 3; }
    mkdir -m 700 -- "$storage" || return 1
    storage_created=yes
    install_abort() {
        local status=$?
        trap - INT TERM HUP EXIT
        if [[ $created_unit == yes ]]; then
            systemctl --user disable --now chetor.service >/dev/null 2>&1 || true
            systemctl --user daemon-reload >/dev/null 2>&1 || true
        fi
        install_cleanup "$runtime" "$name" "$unit" "$created_unit" "$created_container"
        [[ $storage_created == yes ]] && rm -rf -- "$storage"
        exit "$status"
    }
    install_rollback() {
        local message=$1
        if [[ $created_unit == yes ]]; then
            systemctl --user disable --now chetor.service >/dev/null 2>&1 || true
            systemctl --user daemon-reload >/dev/null 2>&1 || true
        fi
        install_cleanup "$runtime" "$name" "$unit" "$created_unit" "$created_container"
        [[ $storage_created == yes ]] && rm -rf -- "$storage"
        trap - INT TERM HUP
        unset -f install_abort install_rollback
        installer_error "$message"
    }
    trap install_abort INT TERM HUP
    mkdir -m 700 -- "$storage/config" "$storage/data" || { install_rollback 'Cannot create private storage directories.'; return 1; }
    install_metadata_write "$storage/.chetor-install" "$image" "$selection" "$name" "$port" "$startup" "$unit" '' "$cpus" "$memory" || {
        install_rollback 'Cannot write installation ownership metadata.'; return 1;
    }
    metadata_created=yes
    installer_password_confirm "$password" || { unset password confirm; install_rollback 'Password confirmation mismatch.'; return 1; }
    if ! printf '%s\n' "$password" | timeout --kill-after=3s 60s "$runtime" run --pull=never --rm -i --userns=keep-id:uid=1000,gid=1000 -v "$storage/config:/workspace/config:Z" "$image" set-web-credentials "$username" >/dev/null 2>&1; then
        unset password confirm; install_rollback 'Credential setup failed.'; return 1
    fi
    unset password confirm
    # keep-id maps the invoking host user to the image's configured UID 1000.
    chmod 700 "$storage/config" "$storage/data"
    bind=127.0.0.1
    if [[ $startup != boot ]] && ! timeout --kill-after=3s 60s "$runtime" run --pull=never -d --name "$name" --label io.chetor.installed=true --userns=keep-id:uid=1000,gid=1000 --restart=unless-stopped -e "CHETOR_HOME=/workspace" -e "CHETOR_LISTEN=0.0.0.0:28780" -v "$storage/config:/workspace/config:Z" -v "$storage/data:/workspace/data:Z" -p "$bind:$port:28780" "${resource_args[@]}" "$image" >/dev/null 2>&1; then
        install_rollback 'Container creation failed.'; return 1
    fi
    [[ $startup == boot ]] || created_container=yes
    if [[ $startup == boot ]]; then
        mkdir -p -- "$unitdir" || { install_rollback 'Cannot create Quadlet directory.'; return 1; }
        cat > "$unit" <<EOF
[Unit]
Description=CHETOR combined gateway
[Container]
Image=$image
Pull=never
ContainerName=$name
Label=io.chetor.installed=true
UserNS=keep-id:uid=1000,gid=1000
Volume=$storage/config:/workspace/config:Z
Volume=$storage/data:/workspace/data:Z
PublishPort=127.0.0.1:$port:28780
Environment=CHETOR_LISTEN=0.0.0.0:28780
[Service]
Restart=on-failure
[Install]
WantedBy=default.target
EOF
        created_unit=yes
        if ! systemctl --user daemon-reload || ! systemctl --user enable --now chetor.service; then
            created_container=yes
            install_rollback 'Quadlet activation failed.'; return 1
        fi
        created_container=yes
    elif [[ $startup == now ]]; then :; elif ! timeout --kill-after=3s 20s "$runtime" stop "$name" >/dev/null 2>&1; then
        install_rollback 'Cannot leave the manual-start container stopped.'; return 1
    fi
    local health=no attempt
    if [[ $startup != manual ]]; then
        for attempt in 1 2 3 4 5 6; do
            if curl -q --silent --fail --max-time 3 --noproxy '' "http://127.0.0.1:$port/" -o /dev/null; then health=yes; break; fi
            sleep 2
        done
        [[ $health == yes ]] || { install_rollback 'Post-installation health check failed; partial installation removed.'; return 1; }
    fi
    trap - INT TERM HUP
    unset -f install_abort install_rollback
    installer_event INFO "Installation complete. Management health: $health. Storage: $storage"
}
installer_install_preflight() {
    INSTALLER_PREFLIGHT_ERROR=''
    [[ $# == 4 ]] || { INSTALLER_PREFLIGHT_ERROR='Invalid installation preflight arguments.'; return 2; }
    local selection=$1 name=$2 storage=$3 port=$4 runtime
    [[ $selection == podman-rootless ]] || { INSTALLER_PREFLIGHT_ERROR='Preflight requires verified rootless Podman.'; return 4; }
    [[ $name == chetor || $name =~ ^chetor-[a-zA-Z0-9_.-]+$ ]] || { INSTALLER_PREFLIGHT_ERROR='Invalid container name.'; return 2; }
    [[ $storage == /* && $storage != / && $storage != *$'\n'* ]] || { INSTALLER_PREFLIGHT_ERROR='Invalid storage path.'; return 2; }
    valid_port "$port" || { INSTALLER_PREFLIGHT_ERROR='Invalid management port.'; return 2; }
    acquire_runtime "$selection" >/dev/null 2>&1 || { INSTALLER_PREFLIGHT_ERROR='Rootless Podman is unavailable for installation preflight.'; return 4; }
    runtime=$(install_runtime "$selection")
    if timeout --kill-after=3s 15s "$runtime" container inspect "$name" >/dev/null 2>&1; then
        INSTALLER_PREFLIGHT_ERROR="Existing container '$name' detected; refusing overwrite."
        return 4
    fi
    if [[ -e $storage ]]; then
        INSTALLER_PREFLIGHT_ERROR="Existing storage at '$storage' detected; refusing overwrite."
        return 4
    fi
    command -v ss >/dev/null 2>&1 || { INSTALLER_PREFLIGHT_ERROR='Cannot check management port: ss is unavailable.'; return 4; }
    if ss -H -ltn "sport = :$port" 2>/dev/null | grep -q .; then
        INSTALLER_PREFLIGHT_ERROR="Management port $port is already in use."
        return 4
    fi
}

inspect_host() {
    local distribution=unknown architecture systemd=no free=unknown runtime
    if [[ -r /etc/os-release ]]; then
        distribution=$( ( . /etc/os-release; printf '%s' "${PRETTY_NAME:-unknown}" ) )
    fi
    architecture=$(uname -m 2>/dev/null || printf unknown)
    [[ -d /run/systemd/system ]] && systemd=yes
    free=$(df -Pk "${HOME:-/}" 2>/dev/null | awk 'NR==2 {print $4 " KiB"}')
    printf 'OS: %s\nArchitecture: %s\nFree storage: %s\nsystemd running: %s\n' "$distribution" "$architecture" "${free:-unknown}" "$systemd"
    for runtime in podman docker; do
        if command -v "$runtime" >/dev/null 2>&1; then
            printf '%s: installed; rootless/rootful capability not verified\n' "$runtime"
        else
            printf '%s: not installed\n' "$runtime"
        fi
    done
    if command -v ss >/dev/null 2>&1; then
        printf 'Management port 28780: '
        if ss -H -ltn 'sport = :28780' 2>/dev/null | grep -q .; then printf 'occupied\n'; else printf 'no listener observed\n'; fi
    else
        printf 'Management port 28780: unknown (ss unavailable)\n'
    fi
    if [[ -e ${HOME:-/}/.local/share/chetor ]]; then
        printf 'Default CHETOR storage: present\n'
    else
        printf 'Default CHETOR storage: not found\n'
    fi
}

usage() {
    cat <<'HELP'
Usage: ./install.sh [--wizard|--help|--doctor|--dry-run|--update|--rollback|--uninstall]
       ./install.sh --acquire MODE RUNTIME CONNECTIVITY SOURCE EXPECTED [--proxy-auth]
       ./install.sh --install IMAGE RUNTIME PORT STORAGE USERNAME STARTUP

--doctor   Inspect local prerequisites without modifying system state.
--dry-run  Show read-only host inspection and current implementation limits.
--wizard   Open the keyboard-driven installer, or numbered plain-text fallback.
--help     Show this help.
--acquire  Acquire an image; see CONTAINER-PACKAGING.md for arguments and limitations.
           Proxy credentials are prompted securely after HTTP 407, or with --proxy-auth.
--install  Install an already acquired image; password prompted securely.

Update, rollback and uninstall require CHETOR_ENABLE_UNVERIFIED_OPERATIONS=1 after review.
HELP
}

main() {
    if [[ ${1-} == --install ]]; then
        shift
        [[ $# == 6 ]] || { usage >&2; return 2; }
        IFS= read -r -s -p 'Web password: ' pass; printf '\n'
        install_container "$1" "$2" "$3" "$4" "$5" "$pass" "$6"
        local status=$?; unset pass; return $status
    fi
    if [[ ${1-} == --acquire ]]; then shift; acquire_image "$@"; return $?; fi
    [[ $# -le 1 ]] || { usage >&2; return 2; }
    case ${1-} in
        --help|-h) usage ;;
        --wizard) installer_tui ;;
        --doctor|--dry-run)
            inspect_host
            installer_event INFO 'Installation execution is not implemented.'
            ;;
        --update) shift; installer_update "$@" ;;
        --rollback) shift; installer_rollback "$@" ;;
        --uninstall) shift; installer_uninstall "$@" ;;
        '') installer_tui ;;
        *) installer_error 'Unknown option. Use --help.'; return 2 ;;
    esac
}

installer_doctor() { inspect_host; }
installer_acquire() { acquire_image "$@"; }
installer_install() { install_container "$@"; }
installer_lifecycle_ready() {
    [[ ${CHETOR_ENABLE_UNVERIFIED_OPERATIONS:-0} == 1 ]] || { installer_error 'Update and uninstall execution disabled until live lifecycle verification.'; return 4; }
    [[ ${1-} == podman-rootless ]] || { installer_error 'Lifecycle operations require verified rootless Podman.'; return 4; }
    command -v podman >/dev/null 2>&1 && command -v timeout >/dev/null 2>&1 && command -v curl >/dev/null 2>&1 || { installer_error 'Podman, timeout and curl are required.'; return 4; }
    [[ -z ${CONTAINER_HOST:-} && -z ${CONTAINER_CONNECTION:-} ]] || { installer_error 'Remote Podman is unsupported.'; return 4; }
    local rootless
    rootless=$(timeout --kill-after=3s 15s podman info --format '{{.Host.Security.Rootless}}' 2>/dev/null) || { installer_error 'Cannot inspect Podman runtime.'; return 4; }
    [[ $rootless == true ]] || { installer_error 'Lifecycle operations require rootless Podman.'; return 4; }
}
installer_container_owned() {
    local label
    label=$(timeout --kill-after=3s 20s podman inspect --format '{{index .Config.Labels "io.chetor.installed"}}' "$1" 2>/dev/null) || return 1
    [[ $label == true ]]
}
installer_health_check() {
    local port=$1 attempt
    for attempt in 1 2 3 4 5 6; do
        if curl -q --silent --fail --max-time 3 --noproxy '' "http://127.0.0.1:$port/" -o /dev/null; then return 0; fi
        sleep 2
    done
    return 1
}
installer_update() {
    [[ $# == 3 ]] || { installer_error 'Usage: installer_update IMAGE podman-rootless NAME'; return 2; }
    local image=$1 selection=$2 name=$3 runtime=podman storage unit port startup old_image old_id cpus memory
    local -a resource_args=() run_args=() old_run_args=()
    [[ $selection == podman-rootless && $name =~ ^chetor-[a-zA-Z0-9_.-]+$ && $image =~ ^[a-zA-Z0-9][a-zA-Z0-9._:/@-]*$ ]] || {
        installer_error 'Invalid update arguments.'; return 2;
    }
    installer_lifecycle_ready "$selection" || return $?
    timeout --kill-after=3s 30s podman image exists "$image" >/dev/null 2>&1 || { installer_error 'Update image must already exist locally.'; return 1; }
    # Validate ownership metadata before stopping or replacing anything.
    installer_container_owned "$name" || { installer_error 'Container is not installer-owned.'; return 4; }
    storage=$(timeout --kill-after=3s 20s podman inspect --format '{{range .Mounts}}{{if eq .Destination "/workspace/config"}}{{.Source}}{{end}}{{end}}' "$name" 2>/dev/null) || storage=''
    [[ $storage == */config ]] || { installer_error 'Container storage cannot be verified.'; return 4; }
    storage=${storage%/config}
    [[ $storage == /* && $storage != / ]] || { installer_error 'Container storage cannot be verified.'; return 4; }
    [[ -d $storage && ! -L $storage && -d $storage/config && ! -L $storage/config && -d $storage/data && ! -L $storage/data ]] || {
        installer_error 'Installation storage directories cannot be verified.'; return 4;
    }
    install_metadata_read "$storage/.chetor-install" && [[ $META_NAME == "$name" && $META_RUNTIME == "$selection" ]] || {
        installer_error 'Container is not a verified CHETOR installation.'; return 4;
    }
    old_image=$META_IMAGE; port=$META_PORT; startup=$META_STARTUP; unit=$META_UNIT; cpus=$META_CPUS; memory=$META_MEMORY
    if [[ $startup == boot && ( -n $cpus || -n $memory ) ]]; then
        installer_error 'Stored resource limits cannot be preserved by this login unit.'; return 4
    fi
    [[ -z $cpus ]] || resource_args+=(--cpus "$cpus")
    [[ -z $memory ]] || resource_args+=(--memory "$memory")
    old_id=$(timeout --kill-after=3s 20s podman inspect --format '{{.Image}}' "$name" 2>/dev/null) || old_id=''
    [[ $old_id =~ ^sha256:[a-f0-9]{64}$ ]] || { installer_error 'Current image ID cannot be retained for rollback.'; return 4; }
    [[ $image != "$old_image" ]] || { installer_error 'Update image matches the installed image.'; return 2; }
    installer_event INFO "Update $name: $old_image to $image; storage preserved."
    installer_confirm 'Apply update? [y/N] ' || { installer_event INFO 'Update cancelled.'; return 3; }
    if [[ $startup == boot ]]; then
        [[ -n $unit && -f $unit && ! -L $unit ]] || { installer_error 'Owned Quadlet unit cannot be verified.'; return 4; }
        command -v systemctl >/dev/null 2>&1 || { installer_error 'systemctl is required for boot startup updates.'; return 4; }
        cp -p -- "$unit" "$unit.rollback" || { installer_error 'Cannot preserve Quadlet rollback copy.'; return 1; }
        sed "s|^Image=.*$|Image=$image|" "$unit" >"$unit.new" || { rm -f -- "$unit.new"; return 1; }
        mv -- "$unit.new" "$unit" || { rm -f -- "$unit.rollback"; installer_error 'Cannot stage updated Quadlet.'; return 1; }
        if ! systemctl --user daemon-reload || ! systemctl --user restart chetor.service; then
            mv -- "$unit.rollback" "$unit" || { installer_error 'Update failed; Quadlet rollback needs manual recovery.'; return 1; }
            systemctl --user daemon-reload >/dev/null 2>&1 || true
            systemctl --user restart chetor.service >/dev/null 2>&1 || true
            installer_error 'Update failed; previous Quadlet restored.'; return 1
        fi
    else
        timeout --kill-after=3s 20s podman stop "$name" >/dev/null 2>&1 || { installer_error 'Cannot stop existing container.'; return 1; }
        if ! timeout --kill-after=3s 20s podman rm "$name" >/dev/null 2>&1; then
            timeout --kill-after=3s 20s podman start "$name" >/dev/null 2>&1 || true
            installer_error 'Cannot remove stopped container; restart attempted.'; return 1
        fi
    run_args=(run --pull=never -d --name "$name" --label io.chetor.installed=true --userns=keep-id:uid=1000,gid=1000 --restart=unless-stopped
            -e CHETOR_HOME=/workspace -e CHETOR_LISTEN=0.0.0.0:28780
            -v "$storage/config:/workspace/config:Z" -v "$storage/data:/workspace/data:Z" -p "127.0.0.1:$port:28780" "${resource_args[@]}" "$image")
    old_run_args=("${run_args[@]}")
    old_run_args[${#old_run_args[@]}-1]=$old_id
        if ! timeout --kill-after=3s 60s podman "${run_args[@]}" >/dev/null 2>&1; then
            if timeout --kill-after=3s 60s podman "${old_run_args[@]}" >/dev/null 2>&1; then
                if [[ $startup == manual ]]; then timeout --kill-after=3s 20s podman stop "$name" >/dev/null 2>&1 || true; fi
                installer_error 'Update failed; previous image restored.'; return 1
            fi
            installer_error 'Update and rollback failed; storage preserved, container requires manual recovery.'; return 1
        fi
        if [[ $startup == manual ]] && ! timeout --kill-after=3s 20s podman stop "$name" >/dev/null 2>&1; then
            timeout --kill-after=3s 20s podman rm "$name" >/dev/null 2>&1 || true
            if ! timeout --kill-after=3s 60s podman "${old_run_args[@]}" >/dev/null 2>&1; then
                installer_error 'Update failed and rollback failed; storage preserved.'; return 1
            fi
            timeout --kill-after=3s 20s podman stop "$name" >/dev/null 2>&1 || true
            installer_error 'Update failed; previous image restored.'; return 1
        fi
    fi
    if [[ $startup != manual ]] && ! installer_health_check "$port"; then
        if [[ $startup == boot ]]; then
            mv -- "$unit.rollback" "$unit" || { installer_error 'Health check failed; Quadlet rollback needs manual recovery.'; return 1; }
            systemctl --user daemon-reload >/dev/null 2>&1 || true
            systemctl --user restart chetor.service >/dev/null 2>&1 || true
        else
            timeout --kill-after=3s 20s podman stop "$name" >/dev/null 2>&1 || true
            timeout --kill-after=3s 20s podman rm "$name" >/dev/null 2>&1 || true
            if ! timeout --kill-after=3s 60s podman "${old_run_args[@]}" >/dev/null 2>&1; then
                installer_error 'Health check failed and rollback failed; storage preserved.'; return 1
            fi
        fi
        installer_error 'Update health check failed; previous image restored.'; return 1
    fi
    if ! install_metadata_write "$storage/.chetor-install" "$image" "$selection" "$name" "$port" "$startup" "$unit" "$old_id" "$cpus" "$memory"; then
        if [[ $startup == boot ]]; then
            if mv -- "$unit.rollback" "$unit"; then
                systemctl --user daemon-reload >/dev/null 2>&1 || true
                systemctl --user restart chetor.service >/dev/null 2>&1 || true
                installer_error 'Metadata write failed; previous Quadlet restored.'; return 1
            fi
        else
            timeout --kill-after=3s 20s podman stop "$name" >/dev/null 2>&1 || true
            timeout --kill-after=3s 20s podman rm "$name" >/dev/null 2>&1 || true
            if timeout --kill-after=3s 60s podman "${old_run_args[@]}" >/dev/null 2>&1; then
                if [[ $startup == manual ]]; then timeout --kill-after=3s 20s podman stop "$name" >/dev/null 2>&1 || true; fi
                installer_error 'Metadata write failed; previous image restored.'; return 1
            fi
        fi
        installer_error 'Metadata write and rollback failed; storage preserved, manual recovery required.'; return 1
    fi
    [[ $startup != boot ]] || rm -f -- "$unit.rollback"
    installer_event COMPLETE "Updated $name; storage preserved."
}
installer_rollback() {
    [[ $# == 3 ]] || { installer_error 'Usage: installer_rollback podman-rootless NAME STORAGE'; return 2; }
    local selection=$1 name=$2 storage=$3 previous
    [[ $selection == podman-rootless && $name =~ ^chetor-[a-zA-Z0-9_.-]+$ && $storage == /* && $storage != / ]] || {
        installer_error 'Invalid rollback arguments.'; return 2;
    }
    installer_lifecycle_ready "$selection" || return $?
    installer_container_owned "$name" || { installer_error 'Container is not installer-owned.'; return 4; }
    install_metadata_read "$storage/.chetor-install" && [[ $META_NAME == "$name" && $META_RUNTIME == "$selection" ]] || {
        installer_error 'Installation ownership cannot be verified.'; return 4;
    }
    previous=$META_PREVIOUS_IMAGE
    [[ -n $previous ]] || { installer_error 'No previous image is recorded for rollback.'; return 4; }
    installer_update "$previous" "$selection" "$name"
}
installer_uninstall() {
    [[ $# == 4 ]] || { installer_error 'Usage: installer_uninstall podman-rootless NAME STORAGE UNIT'; return 2; }
    local selection=$1 name=$2 storage=$3 unit=$4
    [[ $selection == podman-rootless && $name =~ ^chetor-[a-zA-Z0-9_.-]+$ && $storage == /* && $storage != / ]] || {
        installer_error 'Invalid uninstall arguments.'; return 2;
    }
    installer_lifecycle_ready "$selection" || return $?
    installer_container_owned "$name" || { installer_error 'Container is not installer-owned.'; return 4; }
    install_metadata_read "$storage/.chetor-install" && [[ $META_NAME == "$name" && $META_RUNTIME == "$selection" && $META_UNIT == "$unit" ]] || {
        installer_error 'Installation ownership cannot be verified.'; return 4;
    }
    [[ -d $storage && ! -L $storage ]] || { installer_error 'Installation storage must be a real directory.'; return 4; }
    if [[ -n $unit ]]; then
        local expected_unit=${XDG_CONFIG_HOME:-$HOME/.config}/containers/systemd/chetor.container
        [[ $unit == "$expected_unit" ]] || { installer_error 'Quadlet path is outside the installer-owned location.'; return 4; }
        command -v systemctl >/dev/null 2>&1 || { installer_error 'systemctl is required to remove the owned unit.'; return 4; }
    fi
    [[ -d $storage/config && ! -L $storage/config && -d $storage/data && ! -L $storage/data ]] || {
        installer_error 'Installation storage directories cannot be verified.'; return 4;
    }
    local mounted_storage
    mounted_storage=$(timeout --kill-after=3s 20s podman inspect --format '{{range .Mounts}}{{if eq .Destination "/workspace/config"}}{{.Source}}{{end}}{{end}}' "$name" 2>/dev/null) || mounted_storage=''
    [[ $mounted_storage == "$storage/config" ]] || { installer_error 'Container storage does not match installation metadata.'; return 4; }
    installer_event INFO "Remove container $name and unit; preserve storage $storage."
    installer_confirm 'Apply uninstall? [y/N] ' || { installer_event INFO 'Uninstall cancelled.'; return 3; }
    if [[ -n $unit ]]; then
        [[ -f $unit && ! -L $unit ]] || { installer_error 'Owned Quadlet unit cannot be verified.'; return 4; }
        systemctl --user disable --now chetor.service || { installer_error 'Cannot stop and disable CHETOR service.'; return 1; }
        systemctl --user daemon-reload || { systemctl --user enable --now chetor.service >/dev/null 2>&1 || true; installer_error 'Cannot reload user systemd; service restoration attempted.'; return 1; }
    else
        timeout --kill-after=3s 20s podman stop "$name" >/dev/null 2>&1 || { installer_error 'Cannot stop CHETOR container.'; return 1; }
    fi
    if ! timeout --kill-after=3s 20s podman rm "$name" >/dev/null 2>&1; then
        if [[ -n $unit ]]; then systemctl --user enable --now chetor.service >/dev/null 2>&1 || true
        else timeout --kill-after=3s 20s podman start "$name" >/dev/null 2>&1 || true; fi
        installer_error 'Container removal failed; restoration attempted.'; return 1
    fi
    if [[ -n $unit ]]; then
        if ! rm -f -- "$unit"; then systemctl --user enable --now chetor.service >/dev/null 2>&1 || true; installer_error 'Container removed; unit restoration attempted.'; return 1; fi
        systemctl --user daemon-reload >/dev/null 2>&1 || true
    fi
    installer_event COMPLETE "Uninstalled $name; storage preserved at $storage."
}
# END BUNDLED OPERATIONS
# BEGIN BUNDLED TUI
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
TUI_INSTALLER_VERSION='0.1.0-alpha.26'
TUI_NATIVE_OUTPUT=no
TUI_LAST_REASON=''
TUI_LAST_RESULT_KIND=''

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
    TUI_VERSION=${TUI_INSTALLER_VERSION:-unknown}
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
tui_acquisition_begin() {
    local route=${TUI_PROXY:-direct}
    tui_restore_terminal
    TUI_NATIVE_OUTPUT=yes
    if [[ $TUI_INTERACTIVE == yes ]]; then
        printf '\033[2J\033[H\033[?25h'
        tui_color 97; tui_reset
        printf '%sCHETOR%s  /  Downloading verified image\n' "$TUI_COLOR_CODE" "$TUI_RESET_CODE"
        printf 'Route: %s\n' "$route"
        printf 'Podman layer transfer follows. Press Ctrl+C to cancel.\n\n'
    else
        printf 'CHETOR / Downloading verified image\nRoute: %s\nPodman layer transfer follows. Press Ctrl+C to cancel.\n\n' "$route"
    fi
}
tui_acquisition_end() {
    TUI_NATIVE_OUTPUT=no
    tui_restore_terminal
    [[ $TUI_INTERACTIVE != yes ]] || printf '\n'
}
tui_result_screen() {
    local kind=$1 reason=${TUI_LAST_REASON:-} title body
    case $kind in
        acquisition-failed)
            title='Image acquisition failed'
            body=${reason:-'The verified image could not be acquired.'}
            body+=$'\nNo container or persistent storage was created.'
            ;;
        installation-refused)
            title='Installation refused'
            body=${reason:-'Installation did not pass its safety checks.'}
            ;;
        installation-failed)
            title='Installation failed'
            body=${reason:-'The installation operation failed.'}
            body+=$'\nInstaller cleanup and rollback were applied where possible.'
            ;;
        installed)
            title='Installation complete'
            body=$(printf 'Management URL: http://127.0.0.1:%s/\nAdministrator: %s' "${TUI_PORT:-28780}" "${TUI_USERNAME:-admin}")
            ;;
        *)
            title='Installation cancelled'
            body=${reason:-'No installation was completed.'}
            ;;
    esac
    tui_screen "$title" "$body" 'Press Enter to return.'
    if (( TUI_ABORT == 0 )); then tui_read_line no || true; fi
}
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
    body=$label
    [[ -z $hint ]] || body+=$'\n'$hint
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
tui_default_image() {
    tui_version || true
    TUI_IMAGE="ghcr.io/ousioo/chetor:${TUI_VERSION:-unknown}"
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
    local result connectivity_error failed_source failed_host release_digest
    TUI_PROXY=${TUI_PROXY:-}
    while :; do
        tui_choose '1/3 Connectivity' 'Direct' 'HTTP proxy' || return $?
        case $TUI_CHOICE in
            Direct) TUI_PROXY=direct; TUI_PROXY_AUTH=''; ACQUIRE_PROXY_USER=''; ACQUIRE_PROXY_PASS='';;
            'HTTP proxy')
                while :; do
                    tui_prompt 'HTTP proxy' 'Proxy host' '127.0.0.1' no 'Enter proxy host. Press Enter to use 127.0.0.1.' || return $?
                    TUI_PROXY_ADDRESS=${TUI_REPLY:-127.0.0.1}
                    tui_prompt 'HTTP proxy' 'Proxy port' '10808' no 'Enter proxy port. Press Enter to use 10808.' || return $?
                    TUI_PROXY_PORT=${TUI_REPLY:-10808}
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
            failed_source=''
            for source_url in https://ghcr.io/v2/; do
                if installer_test_connectivity "$TUI_PROXY" "$source_url"; then
                    tui_panel 'Source reachable' "$source_url: available via selected route"
                else
                    result=$?
                    failed_source=$source_url
                    connectivity_error=${INSTALLER_CONNECTIVITY_ERROR:-"request failed ($result)"}
                    break
                fi
            done
            if [[ -z ${connectivity_error:-} ]]; then
                if acquire_registry_digest "$TUI_PROXY" "ghcr.io/ousioo/chetor:$TUI_INSTALLER_VERSION"; then
                    release_digest=$REPLY
                    connectivity_error=''
                    tui_panel 'Connectivity result' "Connection succeeded using ${TUI_PROXY/direct/direct connection}."
                    break
                else
                    connectivity_error=${INSTALLER_CONNECTIVITY_ERROR:-'Cannot verify the GHCR release manifest.'}
                    failed_source=${INSTALLER_CONNECTIVITY_SOURCE:-https://ghcr.io/v2/ousioo/chetor/manifests/$TUI_INSTALLER_VERSION}
                    result=1
                fi
            else
                result=${result:-1}
            fi
            connectivity_error=${INSTALLER_CONNECTIVITY_ERROR:-"Connectivity test failed (status $result)."}
            failed_host=${failed_source#*://}
            failed_host=${failed_host%%/*}
            failed_host=${failed_host%%:*}
            TUI_MENU_BODY="Source: $failed_source
Hostname: $failed_host
Route: $TUI_PROXY
Reason: $connectivity_error
The selected route remains required. No direct fallback was attempted."
            tui_choose 'Connectivity test failed' 'Retry' 'Back'
            result=$?
            TUI_MENU_BODY=''
            if (( result != 0 )); then [[ $TUI_ACTION == back ]] && continue 2; return "$result"; fi
            case $TUI_CHOICE in
                Retry) continue;;
                Back) continue 2;;
            esac
        done
        TUI_EXPECTED=$release_digest
        TUI_SOURCE="ghcr.io/ousioo/chetor@$release_digest"
        TUI_IMAGE=$TUI_SOURCE
        TUI_MODE=registry
        tui_panel 'Release image verified' "CHETOR $TUI_VERSION\nImage: $TUI_SOURCE\nDigest verified from the authenticated GHCR version manifest over the selected route."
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
    TUI_LAST_REASON=''
    TUI_LAST_RESULT_KIND=''
    TUI_PORT=28780 TUI_USERNAME=admin TUI_PASSWORD='' TUI_STORAGE=${HOME:-/}/.local/share/chetor
    TUI_CONTEXT=''
    TUI_NAME=chetor TUI_STARTUP=now
    TUI_PROXY='' TUI_PROXY_AUTH=''
    TUI_MODE='' TUI_SOURCE='' TUI_EXPECTED=''
    TUI_MENU_BODY=''
    tui_default_image
    TUI_RUNTIME=''
    while :; do
        case $step in
            1)
                tui_connectivity_screen; result=$?
                if (( result == 0 )); then
                    INSTALLER_DETECTED_RUNTIME=''; INSTALLER_DETECTED_PRIVILEGE=''; INSTALLER_RUNTIME_ERROR=''
                    if installer_detect_runtime 2>/dev/null; then
                        TUI_RUNTIME=${INSTALLER_DETECTED_RUNTIME:-podman-rootless}
                        step=3; continue
                    fi
                    TUI_RUNTIME_ERROR=${INSTALLER_RUNTIME_ERROR:-'Rootless Podman detection failed.'}
                    TUI_LAST_RESULT_KIND=installation-refused
                    TUI_LAST_REASON=$TUI_RUNTIME_ERROR
                    TUI_MENU_BODY=$TUI_RUNTIME_ERROR
                    tui_choose 'Installation requirements unavailable' 'System diagnostics' 'Back' || { tui_install_cleanup_secrets; return 4; }
                    TUI_MENU_BODY=''
                    if [[ $TUI_CHOICE == 'System diagnostics' ]]; then tui_diagnostics; fi
                    tui_install_cleanup_secrets
                    return 4
                fi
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
                            tui_acquisition_begin
                            installer_acquire archive "$TUI_RUNTIME" offline "$TUI_SOURCE" "$TUI_EXPECTED"
                            result=$?
                            tui_acquisition_end
                        else
                            local -a acquire_args=()
                            if [[ $TUI_MODE == registry ]]; then acquire_args=(registry "$TUI_RUNTIME" "$TUI_PROXY" "$TUI_SOURCE" "$TUI_EXPECTED")
                            else acquire_args=(build "$TUI_RUNTIME" "$TUI_PROXY" "$TUI_CONTEXT" "$TUI_IMAGE"); fi
                            if [[ $TUI_PROXY_AUTH == yes || -n ${ACQUIRE_PROXY_USER:-} ]]; then acquire_args+=(--proxy-auth); fi
                            tui_acquisition_begin
                            installer_acquire "${acquire_args[@]}"
                            result=$?
                            tui_acquisition_end
                        fi
                        if (( result != 0 )); then
                            TUI_LAST_STATUS=$result
                            case $result in 3|4|129|130|143) TUI_LAST_RESULT_KIND=cancelled;; *) TUI_LAST_RESULT_KIND=acquisition-failed;; esac
                            TUI_LAST_REASON=${TUI_LAST_REASON:-'The selected release image could not be acquired.'}
                            tui_install_cleanup_secrets
                            return "$result"
                        fi
                        if [[ $TUI_MODE == registry ]] && ! installer_verify_release_image "$TUI_RUNTIME" "$TUI_SOURCE" "$TUI_INSTALLER_VERSION"; then
                            TUI_LAST_STATUS=1
                            TUI_LAST_RESULT_KIND=acquisition-failed
                            TUI_LAST_REASON=${TUI_LAST_REASON:-'The acquired image failed release verification.'}
                            tui_install_cleanup_secrets
                            return 1
                        fi
                        if [[ ${CHETOR_ENABLE_UNVERIFIED_INSTALL:-0} != 1 ]]; then
                            tui_panel 'Image ready; installation gated' 'Image acquisition completed. Installation remains disabled until image and gateway initialization are verified.'
                            TUI_LAST_STATUS=4
                            TUI_LAST_RESULT_KIND=installation-refused
                            TUI_LAST_REASON='Installation remains disabled by the release safety gate.'
                            tui_install_cleanup_secrets
                            return 4
                        fi
                        if installer_install_preflight "$TUI_RUNTIME" "$TUI_NAME" "$TUI_STORAGE" "$TUI_PORT"; then
                            :
                        else
                            preflight_error=${INSTALLER_PREFLIGHT_ERROR:-'Installation preflight failed.'}
                            tui_panel 'Installation unavailable' "$preflight_error"
                            TUI_LAST_STATUS=4
                            TUI_LAST_RESULT_KIND=installation-refused
                            TUI_LAST_REASON=$preflight_error
                            tui_install_cleanup_secrets
                            return 4
                        fi
                        tui_admin_screen || { result=$?; TUI_LAST_STATUS=$result; tui_install_cleanup_secrets; return "$result"; }
                        if ! tui_confirm '3/3 Confirm installation' "Install CHETOR on host loopback only at 127.0.0.1:$TUI_PORT?"; then
                            TUI_LAST_STATUS=4
                            TUI_LAST_RESULT_KIND=cancelled
                            TUI_LAST_REASON='Installation cancelled before applying changes.'
                            tui_install_cleanup_secrets
                            return 4
                        fi
                        installer_event RUNNING 'Starting the selected installation operation.'
                        installer_install "$TUI_IMAGE" "$TUI_RUNTIME" "$TUI_PORT" "$TUI_STORAGE" "$TUI_USERNAME" "$TUI_PASSWORD" "$TUI_STARTUP" "$TUI_NAME"
                        result=$?
                        (( result == 3 )) || TUI_LAST_STATUS=$result
                        if (( result == 0 )); then
                            TUI_LAST_RESULT_KIND=installed
                            TUI_LAST_REASON='Installation completed.'
                        elif (( result == 3 || result == 4 || result == 129 || result == 130 || result == 143 )); then
                            TUI_LAST_RESULT_KIND=cancelled
                            TUI_LAST_REASON=${TUI_LAST_REASON:-'Installation cancelled; owned partial resources were cleaned up.'}
                        else
                            TUI_LAST_RESULT_KIND=installation-failed
                            TUI_LAST_REASON=${TUI_LAST_REASON:-'Container setup or the post-installation check failed.'}
                        fi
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
    installer_event() {
        case ${1-} in ERROR|FAILED|UNAVAILABLE) TUI_LAST_REASON=${2-};; esac
        if [[ $TUI_NATIVE_OUTPUT == yes ]]; then
            [[ ${1-} == RUNNING ]] || printf '\n%s: %s\n' "${1:-INFO}" "${2-}"
        else
            tui_screen "$1" "$2"
        fi
    }
    installer_confirm() { return 0; }
    installer_password_confirm() { return 0; }
    tui_prepare
    TUI_LAST_STATUS=0
    trap 'tui_signal 130' INT
    trap 'tui_signal 143' TERM
    trap 'tui_signal 129' HUP
    trap 'tui_install_cleanup_secrets; tui_restore_terminal' EXIT
    while :; do
        if tui_choose 'Welcome to CHETOR' 'Start' 'Exit'; then result=0; else result=$?; fi
        if (( result != 0 )); then [[ $TUI_ACTION == cancel ]] && break; continue; fi
        selection=$TUI_CHOICE
        case $selection in
            Start)
                TUI_LAST_REASON=''
                TUI_LAST_RESULT_KIND=''
                if tui_install_wizard; then result=0; else result=$?; fi
                if [[ -z $TUI_LAST_RESULT_KIND ]]; then
                    case $result in
                        0) TUI_LAST_RESULT_KIND=installed; TUI_LAST_REASON='Installation completed.';;
                        3|4|129|130|143) TUI_LAST_RESULT_KIND=cancelled; TUI_LAST_REASON=${TUI_LAST_REASON:-'No installation was completed.'};;
                        *) TUI_LAST_RESULT_KIND=installation-failed; TUI_LAST_REASON=${TUI_LAST_REASON:-'The installation workflow failed.'};;
                    esac
                fi
                # The signal handler marks the loop for exit. Clear that marker
                # while the user acknowledges the persistent cancellation result.
                if [[ $TUI_LAST_RESULT_KIND == cancelled ]]; then TUI_ABORT=0; fi
                tui_result_screen "$TUI_LAST_RESULT_KIND"
                ;;
            Exit) break;;
        esac
        (( TUI_ABORT == 0 )) || break
    done
    tui_restore_terminal
    trap - INT TERM HUP EXIT
    return "$TUI_LAST_STATUS"
}
# END BUNDLED TUI

bootstrap_source_archive() {
    [[ $# == 3 ]] || { installer_error 'Usage: install.sh --source-archive SOURCE TRUSTED_SHA256 DESTINATION'; return 2; }
    local source=$1 expected=$2 destination=$3 archive actual stage entry
    [[ $expected =~ ^[a-fA-F0-9]{64}$ ]] || { installer_error 'Trusted source archive SHA256 is required.'; return 2; }
    [[ $destination == /* && $destination != / && ! -e $destination && ! -L $destination ]] || { installer_error 'Destination must be an unused absolute path.'; return 2; }
    archive=$(umask 077; mktemp "${TMPDIR:-/tmp}/chetor-source.XXXXXXXX") || { installer_error 'Cannot create private source archive.'; return 1; }
    stage=$(umask 077; mktemp -d "${TMPDIR:-/tmp}/chetor-stage.XXXXXXXX") || { rm -f -- "$archive"; installer_error 'Cannot create private staging directory.'; return 1; }
    if [[ -f $source && -r $source ]]; then
        cp -- "$source" "$archive" || { rm -f -- "$archive"; rmdir -- "$stage"; installer_error 'Cannot copy source archive.'; return 1; }
    elif [[ $source == https://* ]]; then
        command -v curl >/dev/null 2>&1 || { rm -f -- "$archive"; rmdir -- "$stage"; installer_error 'curl is required for remote source acquisition.'; return 1; }
        if ! env -u HTTP_PROXY -u HTTPS_PROXY -u ALL_PROXY -u NO_PROXY -u http_proxy -u https_proxy -u all_proxy -u no_proxy timeout --kill-after=5s 600s curl --fail --location --proto '=https' --tlsv1.2 --silent --show-error --output "$archive" "$source"; then
            rm -f -- "$archive"; rmdir -- "$stage"; installer_error 'Remote source archive acquisition failed.'; return 1
        fi
    else
        rm -f -- "$archive"; rmdir -- "$stage"; installer_error 'Source must be a readable local archive or HTTPS URL.'; return 2
    fi
    actual=$(sha256sum -- "$archive") || { rm -f -- "$archive"; rmdir -- "$stage"; installer_error 'Cannot hash source archive.'; return 1; }
    [[ ${actual%% *} == "${expected,,}" ]] || { rm -f -- "$archive"; rmdir -- "$stage"; installer_error 'Source archive checksum mismatch.'; return 1; }
    local listing
    listing=$(tar -tzf "$archive") || { rm -f -- "$archive"; rmdir -- "$stage"; installer_error 'Source archive listing failed.'; return 1; }
    while IFS= read -r entry; do
        [[ $entry != /* && $entry != .. && $entry != ../* && $entry != */../* && $entry != */.. ]] || { rm -f -- "$archive"; rmdir -- "$stage"; installer_error 'Source archive contains an unsafe path.'; return 1; }
    done <<< "$listing"
    if ! tar -tvzf "$archive" | awk 'substr($0, 1, 1) != "-" && substr($0, 1, 1) != "d" { bad=1 } END { exit bad }'; then
        rm -f -- "$archive"; rmdir -- "$stage"; installer_error 'Source archive contains links or special files.'; return 1
    fi
    if ! tar -xzf "$archive" -C "$stage" --no-same-owner --no-same-permissions; then rm -f -- "$archive"; rm -rf -- "$stage"; installer_error 'Source archive extraction failed.'; return 1; fi
    rm -f -- "$archive"
    local -a roots=("$stage"/*)
    [[ ${#roots[@]} == 1 && -d ${roots[0]} && -f ${roots[0]}/Cargo.toml ]] || { rm -rf -- "$stage"; installer_error 'Source archive layout is not trusted CHETOR source.'; return 1; }
    mv -- "${roots[0]}" "$destination" || { rm -rf -- "$stage"; installer_error 'Cannot publish verified source checkout.'; return 1; }
    rmdir -- "$stage"
    installer_event INFO 'Verified source checkout acquired.'
}


installer_tui() { tui_run; }
if [[ ${BASH_SOURCE[0]} == "$0" ]]; then
    if [[ ${1-} == --source-archive ]]; then shift; bootstrap_source_archive "$@"; else main "$@"; fi
fi
