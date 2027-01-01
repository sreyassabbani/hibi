# Outlives the Hibi that asked to restart: waits for it to be gone, starts the new build, and
# sees that it comes up. `sh -c <this> hibi-restart PID FOLDER OPEN BUNDLE PREVIOUS NOTIFY
# SECONDS [NAME=VALUE...]`, the last being the variables the new Hibi is started with.
#
# In FOLDER the new Hibi writes `claim` (its pid) as soon as it takes the session up and `ready`
# once its window is drawing.

pid=$1 dir=$2 open=$3 bundle=$4 previous=$5 notify=$6 seconds=$7
shift 7
ticks=$((seconds * 20))
# The variables, as the arguments `open` takes them.
count=$#
i=0
while [ "$i" -lt "$count" ]; do
    value=$1
    shift
    set -- "$@" --env "$value"
    i=$((i + 1))
done

alive() { kill -0 "$1" 2>/dev/null; }
claimer() { cat "$dir/claim" 2>/dev/null; }

# Waits for the Hibi to exist and then to be drawing. 0 once it is, 1 if it died or never came,
# 2 if it is still alive but slow, which is no reason to start another.
arrive() {
    n=0
    while [ "$n" -lt "$ticks" ]; do
        [ -f "$dir/ready" ] && return 0
        who=$(claimer)
        if [ -n "$who" ] && ! alive "$who"; then
            [ -f "$dir/ready" ] && return 0
            return 1
        fi
        sleep 0.05
        n=$((n + 1))
    done
    who=$(claimer)
    [ -n "$who" ] && alive "$who" && return 2
    return 1
}

done_with() {
    rm -rf "$dir"
    exit 0
}

# Ends with the outcome of `arrive`, unless that was not to start another.
attempt() {
    rm -f "$dir/claim"
    "$open" -n "$@" || return 1
    arrive
    case $? in
    0) done_with ;;
    2) exit 0 ;;
    esac
    return 1
}

n=0
while alive "$pid"; do
    # The old Hibi is not going: it is still there to be used, so nothing is started.
    if [ "$n" -ge "$ticks" ]; then
        rm -rf "$dir"
        exit 1
    fi
    sleep 0.05
    n=$((n + 1))
done
# Launch Services lists the old app for a moment after it exits, and would only bring it forward.
if [ -x /usr/bin/lsappinfo ]; then
    n=0
    while [ "$n" -lt 100 ]; do
        case "$(/usr/bin/lsappinfo find "pid=$pid" 2>/dev/null)" in
        *ASN:*) sleep 0.02 ;;
        *) break ;;
        esac
        n=$((n + 1))
    done
fi

# Somebody opened Hibi themselves in the meantime, and it took the session up.
who=$(claimer)
if [ -n "$who" ] && alive "$who"; then
    arrive
    case $? in
    0) done_with ;;
    2) exit 0 ;;
    esac
fi

n=0
while [ ! -d "$bundle" ] && [ "$n" -lt "$ticks" ]; do
    sleep 0.05
    n=$((n + 1))
done

# With the session; without it, in case it is what stops the new build; and the old build, if
# it is still somewhere, as it is in the Nix store.
attempt "$@" "$bundle"
: >"$dir/plain"
attempt "$@" "$bundle"
if [ -n "$previous" ] && [ -d "$previous" ]; then
    rm -f "$dir/plain"
    attempt "$@" "$previous"
fi

# The next Hibi the person opens takes the session up.
rm -f "$dir/plain" "$dir/claim"
"$notify" -e 'display alert "Hibi couldn’t restart" message "Nothing is lost. Open Hibi again to get your tabs and unsaved notes back."' >/dev/null 2>&1
exit 1
