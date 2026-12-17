#include <string.h>
#include <sys/file.h>
#include <unistd.h>

extern int hermes_analytics_run(void);
int main(int argc, char **argv) {
    // Совместная с сервером flock: после выхода копия открытого дескриптора остаётся у manage.command.
    if (argc == 2 && !strcmp(argv[1], "--lock-stdin")) {
        return flock(STDIN_FILENO, LOCK_EX | LOCK_NB) == 0 ? 0 : 1;
    }
    return hermes_analytics_run();
}
