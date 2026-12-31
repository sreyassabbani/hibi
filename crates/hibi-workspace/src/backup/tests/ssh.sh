#!/bin/sh
root="$HIBI_TEST_SERVERS"
case " $* " in
    *" -G "*)
        for host; do :; done
        cat "$root/alias/$host" 2>/dev/null || echo "hostname $host"
        exit 0 ;;
esac
while [ $# -gt 1 ]; do
    case $1 in
        -o | -p) shift 2 ;;
        -*) shift ;;
        *) host=$1; shift ;;
    esac
done
verb=${1%% *}
path=${1#* }; path=${path#\'}; path=${path%\'}; path=${path#/}; path=${path%.git}
host=${host##*@}
case $host in
    https.*) how=https; host=${host#https.} ;;
    *) how=ssh ;;
esac
dir="$root/$host/$path"
case ${HOME##*/} in
    anonymous*)
        echo "anonymous $verb $host/$path" >>"$root/log"
        [ -f "$dir.public" ] || {
            echo "fatal: could not read Username for 'https://$host': terminal prompts disabled" >&2
            exit 128
        } ;;
    *)
        echo "$how $verb $host/$path" >>"$root/log"
        [ -f "$root/$host/$how.hangs" ] && exec sleep 60
        if [ -f "$root/$host/$how.fails" ]; then
            cat "$root/$host/$how.fails" >&2
            exit 128
        fi ;;
esac
[ -d "$dir" ] || { echo "ERROR: Repository not found." >&2; exit 128; }
if [ "$verb" = git-receive-pack ] && [ -f "$root/$host/$how.readonly" ]; then
    echo "ERROR: The key you are authenticating with has been marked as read only." >&2
    exit 128
fi
exec "$verb" "$dir"
