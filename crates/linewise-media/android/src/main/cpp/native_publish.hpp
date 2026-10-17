#pragma once
#include <cerrno>
#include <fcntl.h>
#include <sys/syscall.h>
#include <unistd.h>

namespace linewise {
enum class PublishResult : int { Published = 0, Exists = 1, Unsupported = 2, Failed = 3 };
inline PublishResult publish_error(int error) {
    if (error == EEXIST || error == ENOTEMPTY) return PublishResult::Exists;
    if (error == ENOSYS || error == EINVAL || error == EOPNOTSUPP) return PublishResult::Unsupported;
    return PublishResult::Failed;
}
inline PublishResult publish_no_replace(const char *source, const char *target) {
#if defined(__NR_renameat2)
    // Linux UAPI RENAME_NOREPLACE = 1. No emulation with exists+rename, and
    // no fallback to an overwrite-capable syscall on unsupported kernels/FS.
    if (syscall(__NR_renameat2, AT_FDCWD, source, AT_FDCWD, target, 1U) == 0)
        return PublishResult::Published;
    return publish_error(errno);
#else
    (void)source; (void)target;
    return PublishResult::Unsupported;
#endif
}
} // namespace linewise
