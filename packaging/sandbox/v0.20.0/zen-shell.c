#include <stdlib.h>
#include <unistd.h>

/* Rebuild zen-shell-linux-amd64 on an amd64 Linux host with:
 * gcc -static -Os -s -o zen-shell-linux-amd64 zen-shell.c
 * The checked-in ELF lets Windows Docker hosts use the same Linux workload.
 */

int main(int argc, char **argv) {
    char **args;
    int index;

    if (argc < 1) {
        return 127;
    }
    setenv("PATH", "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin", 1);
    setenv("PYTHONDONTWRITEBYTECODE", "1", 0);
    setenv("PYTHONUNBUFFERED", "1", 0);
    setenv("HOME", "/tmp", 0);
    args = calloc((size_t)argc + 1, sizeof(char *));
    if (args == NULL) {
        return 127;
    }
    args[0] = "/bin/sh";
    for (index = 1; index < argc; index++) {
        args[index] = argv[index];
    }
    execv("/bin/sh", args);
    return 127;
}
