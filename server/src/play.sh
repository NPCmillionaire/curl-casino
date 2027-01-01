# Curl Casino. To play, put "| sh" after the curl command that got you this.
#
# Play chips only. This needs nothing but curl and standard tools. It writes
# one file, ~/.config/curl-casino/token, and only if you say yes when you quit.
# The server decides every result; this script reads keys and draws replies.
# Nothing runs until the last line, so a cut-off download does nothing.

url='@URL@'
game='@GAME@'

die() {
    printf '%s\n' "$1" >&2
    exit 1
}

# One random value of $1 bytes, as hex.
random_hex() {
    od -An -tx1 -N "$1" /dev/urandom | tr -d ' \n'
}

# curl with the login passed on standard input, so it never shows in `ps`.
api() {
    printf 'header = "Authorization: Bearer %s"\n' "$token" |
        curl -sN -K - --connect-timeout 10 --max-time 30 "$@"
}

# Sets $body and $code from a request.
fetch() {
    body=$(api -w '\n%{http_code}' "$@") || return 1
    code=${body##*"$newline"}
    body=${body%"$newline"*}
}

# The value of $1 in $body.
field() {
    printf '%s\n' "$body" | sed -n "s/^$1=//p"
}

# Sets $key to one key press. Leaves if the terminal has gone away. Each wait
# lasts two seconds at most, so a Ctrl-C that lands just before one still works.
read_key() {
    key=
    while [ -z "$key" ]; do
        [ -t 3 ] || exit 1
        key=$(dd bs=1 count=1 <&3 2>/dev/null; printf x)
        key=${key%x}
    done
}

# Throws away keys pressed while something was being drawn.
drop_keys() {
    stty min 0 time 0 <&3
    while [ -n "$(dd bs=256 count=1 <&3 2>/dev/null | od -An -tx1)" ]; do :; done
    stty min 0 time 20 <&3
}

leave_screen() {
    printf '\033[?25h\033[?1049l' >&3
}

# Draws the shared crash round in the background until stop_watch. The server
# sends every frame with its position, so it can share the screen with prompts.
# Ctrl-C must not end this loop by itself: its curl ignores Ctrl-C, and would be
# left drawing with nothing to stop it.
watch_crash() {
    (
        trap - EXIT HUP
        trap '' INT
        trap 'kill $! 2>/dev/null; exit' TERM
        while kill -0 $$; do
            printf 'header = "Authorization: Bearer %s"\n' "$token" |
                curl -fsN -K - --connect-timeout 10 -o /dev/tty \
                    "$url/v1/crash/watch?style=$style" &
            wait $!
            printf '\033[6;1H  Reconnecting...\033[K' >&3
            sleep 1 &
            wait $!
        done
    ) 2>/dev/null &
    watcher=$!
}

stop_watch() {
    [ -n "$watcher" ] || return 0
    kill "$watcher" 2>/dev/null
    wait "$watcher" 2>/dev/null
    watcher=
}

restore() {
    trap - EXIT
    stop_watch
    stty "$saved_tty" <&3
    [ -n "$left" ] || leave_screen
}

log_in() {
    guest=yes
    token=
    if [ -e "$token_file" ]; then
        token=$(cat "$token_file" 2>/dev/null)
        case $token in
            *[!0-9a-f]*) token= ;;
        esac
        [ ${#token} -eq 64 ] || token=
        if [ -n "$token" ]; then
            fetch "$url/v1/me" || die "Can't reach the casino. Try again soon."
            case $code in
                200) guest= ;;
                401) ;;
                *) die "The casino had a problem. Try again soon." ;;
            esac
        fi
        [ -z "$guest" ] || note="Saved login didn't work, playing as a guest."
    fi
    if [ -n "$guest" ]; then
        token=
        fetch -X POST "$url/v1/guest" || die "Can't reach the casino. Try again soon."
        [ "$code" = 200 ] || die "$body"
        token=$(field token)
    fi
    name=$(field name)
}

show_menu() {
    stop_watch
    game=menu
    printf '\033[H\033[2J' >&3
    printf 'CURL CASINO   %s\n\n' "$name" >&3
    printf '  [1] slots\n  [2] coinflip\n  [3] dice\n  [4] baccarat\n  [5] crash\n\n  [q]uit\n' >&3
}

# Opens the table for $1 and says how many chips there are.
open_game() {
    stop_watch
    game=$1
    last=
    case $game in
        slots | buffalo | fortune) keys='[space] spin' last=spin ;;
        coinflip) keys='[h]eads  [t]ails' ;;
        dice) keys='[u]nder 7  [s]even  [o]ver 7' ;;
        baccarat) keys='[p]layer  [b]anker  [t]ie' ;;
        crash) keys='[b]et  [space] cash out' ;;
    esac
    printf '\033[H\033[2J' >&3
    printf 'CURL CASINO  %s  %s\n%s\n' "$game" "$name" "$keys" >&3
    case $game in
        slots | buffalo | fortune) printf '[+/-] bet  [r]efill\n' >&3 ;;
        crash) printf '[+/-] bet  [a]uto cash-out  [r]efill\n' >&3 ;;
        *) printf '[space] again  [+/-] bet  [r]efill\n' >&3 ;;
    esac
    printf '[m]enu  [q]uit\n' >&3
    case $game in
        slots | buffalo | fortune)
            printf '[1] classic  [2] buffalo  [3] fortune' >&3
            ;;
    esac
    if [ -z "$note" ] && fetch "$url/v1/me" && [ "$code" = 200 ]; then
        note="You have $(field balance) chips"
    fi
    prompt "$note"
    note=
    [ "$game" != crash ] || watch_crash
}

prompt() {
    shown="bet $bet"
    if [ "$game" = crash ] && [ -n "$auto" ]; then
        shown="$shown auto $(auto_name)"
    fi
    printf '\033[15;1H\033[J%s > %s' "$shown" "$1" >&3
}

auto_name() {
    case $auto in
        150) printf 1.5x ;;
        *) printf '%sx' "${auto%00}" ;;
    esac
}

# Bets on $1. The ID stays the same until the server answers, so a bet whose
# reply was lost is shown again rather than charged twice.
play() {
    if [ -z "$bet_id" ]; then
        bet_id=$(random_hex 16)
        bet_seed=$(random_hex 32)
        bet_game=$game
        bet_pick=$1
        bet_size=$bet
        [ "$1" != spin ] || bet_pick=
    fi
    last=$1
    message='Connection lost. Press a bet key to finish that bet.'
    for try in 1 2; do
        printf '\033[6;1H\033[J' >&3
        code=$(api -o /dev/tty -w '%{http_code}' \
            -d "id=$bet_id" -d "bet=$bet_size" -d "client_seed=$bet_seed" \
            -d "style=$style" -d "pick=$bet_pick" \
            "$url/v1/play/$bet_game") || continue
        case $code in
            [234]??)
                bet_id=
                message=
                break
                ;;
        esac
    done
    drop_keys
    prompt "$message"
}

# Joins the next crash round. As in play, a bet whose reply was lost keeps its
# ID, so pressing again cannot charge twice.
crash_bet() {
    if [ -z "$crash_id" ]; then
        crash_id=$(random_hex 16)
        crash_seed=$(random_hex 32)
        crash_size=$bet
        crash_auto=$auto
    fi
    message='Connection lost. Press b to check that bet.'
    for try in 1 2; do
        fetch -d "id=$crash_id" -d "bet=$crash_size" -d "client_seed=$crash_seed" \
            -d "auto=$crash_auto" "$url/v1/crash/bet" || continue
        case $code in
            [234]??)
                crash_id=
                message=$body
                break
                ;;
        esac
    done
    drop_keys
    prompt "$message"
}

cash_out() {
    message='Connection lost. Press space again.'
    for try in 1 2; do
        fetch -X POST "$url/v1/crash/cashout" || continue
        case $code in
            [234]??)
                message=$body
                break
                ;;
        esac
    done
    drop_keys
    prompt "$message"
}

change_auto() {
    case $auto in
        '') auto=150 ;;
        150) auto=200 ;;
        200) auto=300 ;;
        300) auto=500 ;;
        500) auto=1000 ;;
        *) auto= ;;
    esac
    prompt
}

change_bet() {
    case $1$bet in
        +10) bet=25 ;;
        +25) bet=50 ;;
        +50) bet=100 ;;
        +100) bet=250 ;;
        +250) bet=500 ;;
        -500) bet=250 ;;
        -250) bet=100 ;;
        -100) bet=50 ;;
        -50) bet=25 ;;
        -25) bet=10 ;;
    esac
    prompt
}

refill() {
    if ! fetch -X POST "$url/v1/refill"; then
        prompt "Connection lost. Try again."
        return
    fi
    case $code in
        200) prompt "You have $(field balance) chips" ;;
        4??) prompt "$body" ;;
        *) prompt 'The casino had a problem. Try again.' ;;
    esac
}

quit() {
    stop_watch
    leave_screen
    left=yes
    if [ -n "$guest" ] && [ ! -e "$token_file" ]; then
        printf 'Save this login to keep your chips? [y/N] ' >&3
        read_key
        printf '\n' >&3
        case $key in
            y | Y)
                if (
                    umask 077
                    mkdir -p "${token_file%/*}" && set -C &&
                        printf '%s\n' "$token" >"$token_file"
                ) 2>/dev/null; then
                    printf 'Saved in %s\n' "$token_file" >&3
                else
                    printf "Couldn't write %s\n" "$token_file" >&3
                fi
                ;;
        esac
    fi
    printf 'Play again: curl -fsSL %s/play | sh\n' "$url" >&3
    exit 0
}

main() {
    [ -z "${ZSH_VERSION:-}" ] || emulate sh
    newline='
'
    command -v curl >/dev/null 2>&1 || die 'Curl Casino needs curl.'
    (: 3<>/dev/tty) 2>/dev/null || die 'Curl Casino needs a terminal.'
    exec 3<>/dev/tty

    style=color
    [ -z "${NO_COLOR:-}" ] || style=mono
    case ${LC_ALL:-${LC_CTYPE:-${LANG:-}}} in
        *UTF-8* | *utf-8* | *UTF8* | *utf8*) ;;
        *) style=ascii ;;
    esac
    [ "${TERM:-dumb}" != dumb ] || style=ascii

    token_file=${HOME:-}/.config/curl-casino/token
    bet=25 bet_id='' note='' left=''
    auto='' crash_id='' watcher=''
    log_in

    saved_tty=$(stty -g <&3) || die 'Curl Casino needs a terminal.'
    trap restore EXIT
    trap 'exit 130' INT
    trap 'exit 129' HUP
    trap 'exit 143' TERM
    stty -icanon -echo min 0 time 20 <&3
    printf '\033[?1049h\033[?25l' >&3

    if [ "$game" = menu ]; then show_menu; else open_game "$game"; fi
    while :; do
        read_key
        case $game:$key in
            *:q | *:Q) quit ;;
            menu:1) open_game slots ;;
            menu:2) open_game coinflip ;;
            menu:3) open_game dice ;;
            menu:4) open_game baccarat ;;
            menu:5) open_game crash ;;
            menu:*) ;;
            slots:[123] | buffalo:[123] | fortune:[123])
                case $key in
                    1) open_game slots ;;
                    2) open_game buffalo ;;
                    3) open_game fortune ;;
                esac
                ;;
            *:m) show_menu ;;
            *:r) refill ;;
            *:+ | *:=) change_bet + ;;
            *:-) change_bet - ;;
            coinflip:h) play heads ;;
            coinflip:t) play tails ;;
            dice:u) play under ;;
            dice:s) play seven ;;
            dice:o) play over ;;
            baccarat:p) play player ;;
            baccarat:b) play banker ;;
            baccarat:t) play tie ;;
            crash:b) crash_bet ;;
            crash:' ') cash_out ;;
            crash:a) change_auto ;;
            *:' ') if [ -n "$last" ]; then play "$last"; else prompt 'Pick a bet first.'; fi ;;
        esac
    done
}

main "$@"
