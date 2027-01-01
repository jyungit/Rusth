# Read-only, non-interactive Linux probe. stdin belongs to the request loop.
# Each reply ends in NUL. Never source OS metadata or evaluate device names.
export LC_ALL=C
PATH=$PATH:/usr/sbin:/sbin:/usr/lib/wsl/lib
exec 2>/dev/null
if [ "$(uname -s)" != Linux ]; then
    printf 'unsupported\000'
    exit
fi
if ! command -v awk >/dev/null || [ ! -r /proc/stat ] || [ ! -r /proc/meminfo ]; then
    printf 'unavailable\000'
    exit
fi

# Bound optional tools independently so a missing driver does not block /proc.
limited() {
    if command -v timeout >/dev/null; then
        timeout -k 1 1 "$@"
    else
        "$@"
    fi
}

# Match df to the kernel's major:minor identifiers, including /dev/mapper links.
# Keep the entire mount point (including spaces). Ignore pseudo/loop mounts.
filesystems() {
    limited df -lPk | awk '
        FILENAME != "-" {
            path = $5
            gsub(/\\040/, " ", path)
            dev[path] = $3
            ro[path] = ($6 ~ /^ro(,|$)/)
            next
        }
        NF >= 6 && $2 ~ /^[0-9]+$/ && $5 ~ /%$/ {
            source = $1
            total = $2
            used = $3
            for (i = 0; i < 5; i++) sub(/^[^[:space:]]+[[:space:]]+/, "")
            if ($0 !~ /^\//) next
            if ($0 != "/" && (ro[$0] || source !~ /^\/dev\// || source ~ /^\/dev\/(loop|zram|ram|sr)[0-9]/)) next
            if (index($0, "\t")) next
            printf "%s\t%s\t%s\t%s\t%s\n", dev[$0] ? dev[$0] : "-", source, total, used, $0
        }
    ' /proc/self/mountinfo - | while IFS="$tab" read -r id source total used mount; do
        node=$(readlink -f "/sys/dev/block/$id")
        if [ -z "$node" ] || [ ! -d "$node" ]; then
            node=$(readlink -f "$source")
            node="/sys/class/block/${node##*/}"
        fi
        # A common LVM or encrypted root has one backing partition. Follow
        # only unambiguous mappings, leaving striped volumes as logical disks.
        for layer in 1 2 3 4; do
            case ${node##*/} in dm-*) ;; *) break ;; esac
            set -- "$node"/slaves/*
            [ "$#" -eq 1 ] && [ -d "$1" ] || break
            node=$(readlink -f "$1")
        done
        [ ! -f "$node/partition" ] || node=${node%/*}
        disk=${node##*/}
        if [ ! -r "$node/stat" ]; then disk=${source##*/}; fi
        rota=-
        if [ -r "$node/queue/rotational" ]; then read -r rota < "$node/queue/rotational"; fi
        printf 'fs\t%s\t%s\t%s\t%s\t%s\t%s\n' "$disk" "$id" "$rota" "$total" "$used" "$mount"
    done
}

counters() {
    read -r uptime rest < /proc/uptime
    read -r label ticks < /proc/stat
    printf 'ticks\t%s\t%s\n' "$uptime" "$ticks"
    for d in $disks; do
        if [ -r "/sys/class/block/$d/stat" ]; then
            read -r a b nr c e f nw rest < "/sys/class/block/$d/stat"
            printf 'io\t%s\t%s\t%s\n' "$d" "$nr" "$nw"
        fi
    done
}

# udev often makes DIMM data available to a regular login. Prefer configured
# transfer rates, preserving the original units when dmidecode is used.
memory_info() {
    if command -v udevadm >/dev/null; then
        info=$(limited udevadm info --query=property --path=/sys/devices/virtual/dmi/id | awk -F= '
            /^MEMORY_DEVICE_[0-9]+_TYPE=.*DDR/ { type = $2 }
            /^MEMORY_DEVICE_[0-9]+_SPEED_MTS=/ && $2 > 0 { speed = $2 }
            /^MEMORY_DEVICE_[0-9]+_CONFIGURED_SPEED_MTS=/ && $2 > 0 { configured = $2 }
            END { if (configured || speed) printf "dimm\t%s\t%s MT/s", type, configured ? configured : speed }')
        if [ -n "$info" ]; then printf '%s\n' "$info"; return; fi
    fi
    if command -v dmidecode >/dev/null; then
        limited dmidecode -t 17 | awk -F": " '
            /^[ \t]*Type: .*DDR/ { type = $2 }
            /^[ \t]*Speed: [0-9]/ { speed = $2 }
            /^[ \t]*Configured (Memory|Clock) Speed: [0-9]/ { configured = $2 }
            END { printf "dimm\t%s\t%s\n", type, configured ? configured : speed }'
    fi
}

inventory() {
    memory_info
    # Share one timeout across all disks. Only read accessible devices and
    # ask smartctl to skip drives in standby. Names are arguments, never code.
    if [ -n "$disks" ] && command -v smartctl >/dev/null; then
        limited sh -c '
            for d do
                [ -b "/dev/$d" ] && [ -r "/dev/$d" ] || continue
                printf "disk %s\n" "$d"
                smartctl -n standby -H "/dev/$d"
            done
        ' sh $disks | awk '
            /^disk / { disk = $2 }
            /^SMART (overall-health self-assessment test result|Health Status):/ {
                if ($NF == "PASSED" || $NF == "OK") print "smart\t" disk "\tgood"
                else if ($0 ~ /FAIL|BAD/) print "smart\t" disk "\tbad"
            }'
    fi
}

temperature() {
    for hw in /sys/class/hwmon/hwmon* /sys/class/thermal/thermal_zone*; do
        if [ -r "$hw/name" ]; then
            read -r name < "$hw/name"
            sensor=$hw/temp1_input
        elif [ -r "$hw/type" ]; then
            read -r name < "$hw/type"
            sensor=$hw/temp
        else
            continue
        fi
        case "$name" in
            coretemp|k10temp|zenpower|cpu_thermal|cpu-thermal|x86_pkg_temp|soc_thermal)
                if [ -r "$sensor" ] && read -r temp < "$sensor"; then
                    printf 'temp\t%s\n' "$temp"
                fi ;;
        esac
    done
}

graphics() {
    nvidia=
    if command -v nvidia-smi >/dev/null; then
        nvidia=$(limited nvidia-smi --query-gpu=index,utilization.gpu,temperature.gpu,memory.used,memory.total,name --format=csv,noheader,nounits | awk '/^[0-9]+,/ {print "nvidia\t" $0}')
        if [ -n "$nvidia" ]; then printf '%s\n' "$nvidia"; fi
    fi
    for card in /sys/class/drm/card[0-9]*; do
        case ${card##*/} in *-*) continue ;; esac
        dir=$card/device
        [ -r "$dir/vendor" ] && [ -r "$dir/device" ] || continue
        read -r vendor < "$dir/vendor"
        case "$vendor" in
            0x10de) [ -z "$nvidia" ] || continue; model=NVIDIA ;;
            0x1002) model=AMD ;;
            0x8086) model=Intel ;;
            *) continue ;;
        esac
        read -r product < "$dir/device"
        model="$model $product"
        if [ -r "$dir/product_name" ]; then
            read -r model < "$dir/product_name"
        elif command -v lspci >/dev/null; then
            if [ -z "$pci_scanned" ]; then
                pci_devices=$(limited lspci -D)
                pci_scanned=1
            fi
            pci=$(readlink -f "$dir")
            desc=$(printf '%s\n' "$pci_devices" | awk -v slot="${pci##*/}" '$1 == slot { sub(/^.*: /, ""); print; exit }')
            [ -z "$desc" ] || model=$desc
        fi
        busy=- temp=- used=- total=-
        if [ -r "$dir/gpu_busy_percent" ]; then read -r busy < "$dir/gpu_busy_percent"; fi
        if [ -r "$dir/mem_info_vram_used" ]; then read -r used < "$dir/mem_info_vram_used"; fi
        if [ -r "$dir/mem_info_vram_total" ]; then read -r total < "$dir/mem_info_vram_total"; fi
        for sensor in "$dir"/hwmon/hwmon*/temp1_input; do
            if [ -r "$sensor" ]; then read -r temp < "$sensor"; break; fi
        done
        printf 'drm\t%s\t%s\t%s\t%s\t%s\t%s\n' "${card##*/}" "$busy" "$temp" "$used" "$total" "$model"
    done
}

sample() {
    mounts=$(filesystems)
    disks=$(printf '%s\n' "$mounts" | awk -F'\t' '$2 ~ /^[a-zA-Z0-9_.!-]+$/ && !seen[$2]++ { print $2 }')
    if [ -z "$started" ]; then
        counters
        sleep 0.2
        started=1
    fi
    if [ "$request" = full ] || [ "$previous" != "$disks" ]; then
        metadata=$(inventory)
        pci_scanned=
    fi
    previous=$disks
    printf '%s\n%s\n' "$mounts" "$metadata"
    awk -F'[ \t]*:[ \t]*' '
        /^processor[ \t]*:/ { count++; socket = 0 }
        /^physical id[ \t]*:/ { socket = $2 }
        /^core id[ \t]*:/ && !seen[socket, $2]++ { cores++ }
        /^model name[ \t]*:/ && !model { model = $2 }
        /^Hardware[ \t]*:/ && !model { model = $2 }
        /^flags[ \t]*:/ && / hypervisor( |$)/ { vm = 1 }
        /^cpu MHz[ \t]*:/ { mhz += $2; n++ }
        END { printf "cpu\t%d\t%d\t%d\t%.0f\t%s\n", count, cores, vm, n ? mhz/n : 0, model }
    ' /proc/cpuinfo
    if [ -r /sys/devices/system/cpu/cpu0/cpufreq/scaling_cur_freq ]; then
        read -r khz < /sys/devices/system/cpu/cpu0/cpufreq/scaling_cur_freq
        printf 'khz\t%s\n' "$khz"
    fi
    temperature
    graphics
    awk '/^(MemTotal|MemAvailable|MemFree|Buffers|Cached|SReclaimable|Shmem|SwapTotal|SwapFree):/ {
        printf "mem\t%s\t%s\n", $1, $2
    }' /proc/meminfo
    counters
}

tab=$(printf '\t')
previous=
started=
os=$(awk -F= '/^PRETTY_NAME=/ {gsub(/"/, "", $2); print $2; exit}' /etc/os-release)
printf 'ready\000'
while IFS= read -r request; do
    case "$request" in
        full|sample)
            printf 'os\t%s\n' "$os"
            sample </dev/null
            printf 'end\000' ;;
        *) break ;;
    esac
done
