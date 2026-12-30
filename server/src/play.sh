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

# Sets $key to one key press. Leaves if the terminal has gone away.
read_key() {
    key=$(dd bs=1 count=1 <&3 2>/dev/null; printf x)
    key=${key%x}
    [ -n "$key" ] || exit 1
}

# Throws away keys pressed while something was being drawn.
drop_keys() {
    stty min 0 time 0 <&3
    while [ -n "$(dd bs=256 count=1 <&3 2>/dev/null | od -An -tx1)" ]; do :; done
    stty min 1 time 0 <&3
}

leave_screen() {
    printf '\033[?25h\033[?1049l' >&3
}

restore() {
    trap - EXIT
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
    game=menu
    printf '\033[H\033[2J' >&3
    printf 'CURL CASINO   %s\n\n' "$name" >&3
    printf '  [1] slots\n  [2] coinflip\n  [3] dice\n  [4] baccarat\n\n  [q]uit\n' >&3
}

# Opens the table for $1 and says how many chips there are.
open_game() {
    game=$1
    last=
    case $game in
        slots) keys='[space] spin' last=spin ;;
        coinflip) keys='[h]eads  [t]ails' ;;
        dice) keys='[u]nder 7  [s]even  [o]ver 7' ;;
        baccarat) keys='[p]layer  [b]anker  [t]ie' ;;
    esac
    printf '\033[H\033[2J' >&3
    printf 'CURL CASINO  %s  %s\n%s\n' "$game" "$name" "$keys" >&3
    if [ "$game" = slots ]; then
        printf '[+/-] bet  [r]efill\n' >&3
    else
        printf '[space] again  [+/-] bet  [r]efill\n' >&3
    fi
    printf '[m]enu  [q]uit\n' >&3
    if [ -z "$note" ] && fetch "$url/v1/me" && [ "$code" = 200 ]; then
        note="You have $(field balance) chips"
    fi
    prompt "$note"
    note=
}

prompt() {
    printf '\033[15;1H\033[Jbet %s > %s' "$bet" "$1" >&3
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
    log_in

    saved_tty=$(stty -g <&3) || die 'Curl Casino needs a terminal.'
    trap restore EXIT
    trap 'exit 130' INT
    trap 'exit 129' HUP
    trap 'exit 143' TERM
    stty -icanon -echo min 1 time 0 <&3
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
            menu:*) ;;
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
            *:' ') if [ -n "$last" ]; then play "$last"; else prompt 'Pick a bet first.'; fi ;;
        esac
    done
}

main "$@"
