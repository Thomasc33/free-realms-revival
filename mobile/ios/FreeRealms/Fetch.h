// The download, `fetch/src/ios.rs`. Call everything from the main thread.
#ifndef FR_FETCH_H
#define FR_FETCH_H
#include <stdbool.h>
#include <stdint.h>

typedef struct FRFetch FRFetch;

typedef enum : uint32_t {
    FRFetchIdle, FRFetchListing, FRFetchComparing, FRFetchDownloading, FRFetchWaiting, FRFetchChecking, FRFetchReady,
    FRFetchFailed,
} FRFetchPhase;

typedef enum : uint32_t {
    FRFetchNoProblem, FRFetchNoSpace, FRFetchOffline, FRFetchNotAllowed, FRFetchHost, FRFetchDamaged, FRFetchRelease,
    FRFetchDisk,
} FRFetchProblem;

typedef struct {
    FRFetchPhase phase;
    FRFetchProblem problem;
    uint64_t done, total; // bytes of this phase
    uint64_t need;        // bytes too few on the disk; while idle, bytes that have to be free
    uint64_t disk;        // bytes the files still take on it
} FRFetchStatus;

FRFetch *fr_fetch_new(const char *folder);
const char *fr_fetch_folder(FRFetch *fetch, bool older);
bool fr_fetch_older_plays(const FRFetch *fetch);
const char *fr_fetch_go_back(FRFetch *fetch); // null: the older files cannot be played
const char *fr_fetch_lacks(FRFetch *fetch, const char *own);
bool fr_fetch_foreign(const FRFetch *fetch, const char *own); // of another release: to be left alone
void fr_fetch_bring(FRFetch *fetch, const char *own); // null: the app's own copy
void fr_fetch_start(FRFetch *fetch, bool mobile_data, bool repair);
void fr_fetch_pause(FRFetch *fetch);
FRFetchStatus fr_fetch_status(const FRFetch *fetch);
void fr_fetch_tidy(FRFetch *fetch);
void fr_fetch_end(FRFetch *fetch);

#endif
