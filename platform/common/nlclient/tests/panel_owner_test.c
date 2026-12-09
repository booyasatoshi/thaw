#include <assert.h>
#include "../src/panel_owner.h"

int main(void) {
    struct panel_owner_watch watch = {0};
    /* A plain pid has no heartbeat obligation. */
    for (unsigned int i = 0; i < 200; i++)
        assert(!panel_owner_stale(&watch, 80, 0, 0));
    /* Each new frame keeps the owner current. */
    for (unsigned int beat = 0; beat < 100; beat++)
        assert(!panel_owner_stale(&watch, 80, beat, 1));
    /* Fifty awake polls with the same beat release a stalled owner. */
    for (unsigned int i = 1; i < PANEL_OWNER_STALE_TICKS; i++)
        assert(!panel_owner_stale(&watch, 80, 99, 1));
    assert(panel_owner_stale(&watch, 80, 99, 1));
    /* A new pid starts its own grace period, even with the same beat. */
    assert(!panel_owner_stale(&watch, 81, 99, 1));
    assert(watch.still == 0);
    /* A removed owner clears accumulated age. */
    assert(!panel_owner_stale(&watch, 0, 0, 0));
    assert(watch.still == 0);
    return 0;
}
