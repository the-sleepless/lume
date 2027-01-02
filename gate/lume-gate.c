/*
 * Keeps what Lume loads with LD_PRELOAD inside the application it was meant for.
 *
 * Lume lists this file first in LD_PRELOAD. Once loaded it takes the variable
 * out of the environment, so nothing the application runs inherits it, and puts
 * it back only for what is still the application:
 *  - the same process replacing itself (wrapper scripts, `exec`);
 *  - the same program again (Chromium and Electron helpers);
 *  - a program in the application's own folder;
 *  - from a shell script, a program that is not one of the system's commands.
 * Something that runs the application another way starts it without the
 * libraries, which is better than loading them into a stranger that dies of it.
 *
 * `environ` is edited by hand: bash replaces getenv and unsetenv with its own,
 * which do not work this early. What runs between vfork and exec must not
 * allocate, so the new environment lives on the stack.
 */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <limits.h>
#include <spawn.h>
#include <stdarg.h>
#include <stdio.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

#define NAME "LD_PRELOAD="
#define NAME_LENGTH (sizeof NAME - 1)

typedef int (*exec_function)(const char *, char *const[], char *const[]);
typedef int (*spawn_function)(pid_t *, const char *, const posix_spawn_file_actions_t *,
                              const posix_spawnattr_t *, char *const[], char *const[]);

static exec_function real_execve, real_execvpe;
static spawn_function real_spawn, real_spawnp;

static char preload[4 * PATH_MAX];
static char folder[PATH_MAX];
static struct stat self;
static pid_t loaded;
static int shell;

static int one_of(const char *text, const char *const *list)
{
    for (; *list; list++)
        if (!strcmp(text, *list))
            return 1;
    return 0;
}

/* Folders that hold everybody's programs. */
static const char *const SHARED[] = {"/usr/bin", "/bin", "/usr/local/bin", "/usr/lib", "/usr/sbin", "/sbin", NULL};
static const char *const SHELLS[] = {"sh", "bash", "dash", "zsh", "fish", "env", "setsid", "nice", "ionice", NULL};

__attribute__((constructor)) static void start(void)
{
    real_execve = (exec_function)dlsym(RTLD_NEXT, "execve");
    real_execvpe = (exec_function)dlsym(RTLD_NEXT, "execvpe");
    real_spawn = (spawn_function)dlsym(RTLD_NEXT, "posix_spawn");
    real_spawnp = (spawn_function)dlsym(RTLD_NEXT, "posix_spawnp");

    char **from = environ, **to = environ;
    for (; from && *from; from++) {
        if (!strncmp(*from, NAME, NAME_LENGTH) && strlen(*from) < sizeof preload)
            strcpy(preload, *from);
        else
            *to++ = *from;
    }
    if (to)
        *to = NULL;

    ssize_t length = readlink("/proc/self/exe", folder, sizeof folder - 1);
    if (length <= 0 || stat("/proc/self/exe", &self)) {
        folder[0] = '\0';
        return;
    }
    folder[length] = '\0';
    char *slash = strrchr(folder, '/');
    if (slash) {
        shell = one_of(slash + 1, SHELLS);
        *slash = '\0';
    }
    loaded = getpid();
}

/* By the folder itself: a relative path or a link names it in other ways. */
static int shared(const char *directory)
{
    struct stat asked, listed;
    if (stat(directory, &asked))
        return 0;
    for (const char *const *entry = SHARED; *entry; entry++)
        if (!stat(*entry, &listed) && asked.st_dev == listed.st_dev && asked.st_ino == listed.st_ino)
            return 1;
    return 0;
}

/* Whether the program at `path` is still the application. */
static int ours(const char *path, int replacing)
{
    if (replacing && getpid() == loaded)
        return 1;
    struct stat target;
    if (stat(path, &target))
        return 0;
    if (target.st_dev == self.st_dev && target.st_ino == self.st_ino)
        return 1;
    /* `./program`, as scripts write it, after `cd` into their folder. */
    char full[PATH_MAX], parent[PATH_MAX];
    if (path[0] != '/') {
        while (!strncmp(path, "./", 2))
            path += 2;
        if (!getcwd(full, sizeof full))
            return 0;
        size_t used = strlen(full);
        if ((size_t)snprintf(full + used, sizeof full - used, "/%s", path) >= sizeof full - used)
            return 0;
        path = full;
    }
    if (shell) {
        const char *slash = strrchr(path, '/');
        if (!slash || (size_t)(slash - path) >= sizeof parent)
            return 0;
        memcpy(parent, path, slash - path);
        parent[slash - path] = '\0';
        return !shared(parent);
    }
    size_t length = strlen(folder);
    return length && !shared(folder) && !strncmp(path, folder, length) && path[length] == '/';
}

static size_t count(char *const list[])
{
    size_t total = 0;
    while (list && list[total])
        total++;
    return total;
}

/* Room to put our list in front of one that was given. */
static size_t room(char *const in[])
{
    size_t length = 0;
    for (; in && *in; in++)
        if (!strncmp(*in, NAME, NAME_LENGTH) && strlen(*in) > length)
            length = strlen(*in);
    return strlen(preload) + length + 2;
}

/* Fills `out`, which has room for two more than `in`, and `merged`. */
static void environment(char *const in[], char **out, char *merged, int keep)
{
    int present = 0;
    size_t length = 0;
    for (size_t i = 0; in && in[i]; i++) {
        char *entry = in[i];
        if (!strncmp(entry, NAME, NAME_LENGTH)) {
            /* Ours does not go to a stranger, whoever kept a copy of it. */
            if (!keep && !strcmp(entry, preload))
                continue;
            present = 1;
            /* A wrapper such as `gamemoderun` writes its own: ours stays first. */
            if (keep && !strstr(entry, preload + NAME_LENGTH)) {
                stpcpy(stpcpy(stpcpy(merged, preload), ":"), entry + NAME_LENGTH);
                entry = merged;
            }
        }
        out[length++] = entry;
    }
    if (keep && !present)
        out[length++] = preload;
    out[length] = NULL;
}

/* The file `execvp` would run, for the decision only. */
static const char *found(const char *file, char *buffer, size_t size)
{
    if (strchr(file, '/'))
        return file;
    const char *path = "/usr/bin";
    for (char **entry = environ; entry && *entry; entry++)
        if (!strncmp(*entry, "PATH=", 5))
            path = *entry + 5;
    while (*path) {
        size_t length = strcspn(path, ":");
        if ((size_t)snprintf(buffer, size, "%.*s/%s", (int)length, path, file) < size && !access(buffer, X_OK))
            return buffer;
        path += length + (path[length] == ':');
    }
    return file;
}

int execve(const char *path, char *const argv[], char *const envp[])
{
    if (!preload[0])
        return real_execve(path, argv, envp);
    char *out[count(envp) + 2], merged[room(envp)];
    environment(envp, out, merged, ours(path, 1));
    return real_execve(path, argv, out);
}

int execvpe(const char *file, char *const argv[], char *const envp[])
{
    if (!preload[0])
        return real_execvpe(file, argv, envp);
    char buffer[PATH_MAX];
    char *out[count(envp) + 2], merged[room(envp)];
    environment(envp, out, merged, ours(found(file, buffer, sizeof buffer), 1));
    return real_execvpe(file, argv, out);
}

int execv(const char *path, char *const argv[])
{
    return execve(path, argv, environ);
}

int execvp(const char *file, char *const argv[])
{
    return execvpe(file, argv, environ);
}

/* The `execl` family does not go through the functions above inside glibc. */
#define GATHER(first, last)                                   \
    size_t total = 1;                                         \
    va_list list;                                             \
    va_start(list, first);                                    \
    while (va_arg(list, const char *))                        \
        total++;                                              \
    va_end(list);                                             \
    char *argv[total + 1];                                    \
    argv[0] = (char *)first;                                  \
    va_start(list, first);                                    \
    for (size_t i = 1; i <= total; i++)                       \
        argv[i] = va_arg(list, char *);                       \
    last;                                                     \
    va_end(list)

int execl(const char *path, const char *argument, ...)
{
    GATHER(argument, (void)0);
    return execve(path, argv, environ);
}

int execlp(const char *file, const char *argument, ...)
{
    GATHER(argument, (void)0);
    return execvpe(file, argv, environ);
}

int execle(const char *path, const char *argument, ...)
{
    char *const *envp;
    GATHER(argument, envp = va_arg(list, char *const *));
    return execve(path, argv, envp);
}

int posix_spawn(pid_t *pid, const char *path, const posix_spawn_file_actions_t *actions,
                const posix_spawnattr_t *attributes, char *const argv[], char *const envp[])
{
    if (!preload[0])
        return real_spawn(pid, path, actions, attributes, argv, envp);
    char *out[count(envp) + 2], merged[room(envp)];
    environment(envp, out, merged, ours(path, 0));
    return real_spawn(pid, path, actions, attributes, argv, out);
}

int posix_spawnp(pid_t *pid, const char *file, const posix_spawn_file_actions_t *actions,
                 const posix_spawnattr_t *attributes, char *const argv[], char *const envp[])
{
    if (!preload[0])
        return real_spawnp(pid, file, actions, attributes, argv, envp);
    char buffer[PATH_MAX];
    char *out[count(envp) + 2], merged[room(envp)];
    environment(envp, out, merged, ours(found(file, buffer, sizeof buffer), 0));
    return real_spawnp(pid, file, actions, attributes, argv, out);
}
