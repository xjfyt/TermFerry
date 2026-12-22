sh -c 'export LC_ALL=C
if [ "$(uname -s)" != Linux ]; then echo tf-unsupported; exit; fi
echo tf-linux
df -Pk / | awk "$1"
for card in /sys/class/drm/card[0-9]*; do
    case "$card" in *-*) continue;; esac
    if [ -r "$card/device/gpu_busy_percent" ]; then echo gpu-ready; break; fi
done
if command -v nvidia-smi >/dev/null && command -v timeout >/dev/null; then echo gpu-ready; fi
ps -eo pid=,pcpu=,rss=,comm= 2>/dev/null | awk "$2"
echo tf-end' sh '
BEGIN {
    if ((getline < "/proc/uptime") > 0) print "up", $1
    if ((getline < "/proc/loadavg") > 0) print "load", $1, $2, $3
    if ((getline < "/proc/stat") > 0 && $1 == "cpu") {
        print "cpu", $2, $3, $4, $5, $6, $7, $8, $9
        while ((getline < "/proc/stat") > 0 && $1 ~ /^cpu[0-9]+$/) cores++
        if (cores) print "cores", cores
    }
    while ((getline < "/proc/meminfo") > 0)
        if (($1 == "MemTotal:" || $1 == "MemAvailable:") && $3 == "kB") print $1, $2
    while ((getline < "/proc/net/dev") > 0)
        if (sub(/:/, " ") && $1 != "lo") print "net", $1, $2, $10
    # Whole disks only. Ignore partitions, loopback, dm, md and multipath layers.
    while ((getline < "/proc/diskstats") > 0)
        if ($3 ~ /^((sd|hd|vd|xvd|dasd)[a-z]+|nvme[0-9]+n[0-9]+|mmcblk[0-9]+)$/)
            print "io", $1 ":" $2, $6, $10
}
NF >= 6 && $NF == "/" {print "disk", $(NF-4), $(NF-3)}
' '
# O(1) storage per list. Keep only the top five and never request args or users.
function rank(kind, score, row, i, j) {
    for (i = 1; i <= 5; i++) {
        if (rows[kind,i] != "" && scores[kind,i] >= score) continue
        for (j = 5; j > i; j--) {
            rows[kind,j] = rows[kind,j-1]
            scores[kind,j] = scores[kind,j-1]
        }
        rows[kind,i] = row
        scores[kind,i] = score
        break
    }
}
$1 ~ /^[0-9]+$/ && $2 ~ /^[0-9]+([.][0-9]+)?$/ && $3 ~ /^[0-9]+$/ && NF >= 4 {
    name = substr($4, 1, 15)
    gsub(/[^a-zA-Z0-9_.+@:-]/, "_", name)
    row = $1 " " $2 " " $3 " " name
    rank("pcpu", $2+0, row)
    rank("rss", $3+0, row)
}
END {
    for (i = 1; i <= 5; i++) {
        if (rows["pcpu",i] != "") print "pcpu", rows["pcpu",i]
        if (rows["rss",i] != "") print "rss", rows["rss",i]
    }
}'
