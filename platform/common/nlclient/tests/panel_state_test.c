#define _DEFAULT_SOURCE
#include <assert.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

typedef unsigned char u8;
#define UI_STATE       "nlclient.state"
#define UI_STATE_NEW   "nlclient.state.new"
#define native_open    open
#define native_read    read
#define native_close   close
#define native_fopen   fopen
#define native_fwrite  fwrite
#define native_fclose  fclose
#define rename_setting rename
#include <fcntl.h>

static int pid = 77, reports;
static int native_getpid(void) { return pid; }
static void bytes_copy(void *to, const void *from, unsigned int count) { memcpy(to, from, count); }
static void native_ui_change(const char *entity, const char *name) {
    assert(entity && name);
    reports++;
}
#include "../src/panel_state.h"

static void read_state(char *out, unsigned int size) {
    FILE *f = fopen(UI_STATE, "r");
    assert(f);
    unsigned int count = (unsigned int)fread(out, 1, size - 1, f);
    out[count] = 0;
    fclose(f);
}

int main(void) {
    char dir[] = "/tmp/panel-state-XXXXXX";
    assert(mkdtemp(dir) && chdir(dir) == 0);
    char shown[UI_STATE_SIZE + 1];
    custom_ui_change("current screen", "logo");
    custom_ui_change("current view", "thermostatview");
    custom_ui_change("current view", "settingsview");
    read_state(shown, sizeof(shown));
    assert(strstr(shown, "77 3\n") == shown);
    assert(strstr(shown, "current screen\tlogo\n"));
    assert(strstr(shown, "current view\tsettingsview\n"));
    assert(!strstr(shown, "thermostatview"));
    assert(reports == 3);

    /* A new nlclient cannot inherit an earlier process's screen report. */
    pid = 78;
    custom_ui_change("current view", "thermostatview");
    read_state(shown, sizeof(shown));
    assert(strstr(shown, "78 1\n") == shown);
    assert(!strstr(shown, "current screen"));

    /* Screen names cannot inject fields into the line protocol. */
    custom_ui_change("current screen", "name\nwith\ttabs");
    read_state(shown, sizeof(shown));
    assert(strstr(shown, "current screen\tname with tabs\n"));
    assert(unlink(UI_STATE) == 0 && chdir("/") == 0 && rmdir(dir) == 0);
    return 0;
}
