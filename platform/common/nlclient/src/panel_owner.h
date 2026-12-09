/* A display owner may advertise an awake-time heartbeat after its pid.
 * Plain pid owners, such as Doom, retain their original lifetime contract. */
#ifndef PANEL_OWNER_H
#define PANEL_OWNER_H

#define PANEL_OWNER_STALE_TICKS 50

struct panel_owner_watch {
    unsigned int pid;
    unsigned int beat;
    unsigned int still;
};

/* Called every 100 ms while nlclient is awake. Suspend advances neither the
 * owner nor this watcher, so a sleeping thermostat never expires an owner. */
static int panel_owner_stale(struct panel_owner_watch *watch, unsigned int pid, unsigned int beat, int has_heartbeat) {
    if (pid <= 1 || !has_heartbeat || watch->pid != pid || watch->beat != beat) {
        watch->pid = pid;
        watch->beat = beat;
        watch->still = 0;
        return 0;
    }
    if (++watch->still < PANEL_OWNER_STALE_TICKS)
        return 0;
    watch->still = 0;
    return 1;
}

#endif
