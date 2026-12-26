// The player's own world, `app/src/transfer_ios.rs`. Call everything from the main thread.
#ifndef FR_TRANSFER_H
#define FR_TRANSFER_H
#include <stdbool.h>
#include <stdint.h>

typedef struct FRTransfer FRTransfer;

// Before fr_start. mark: what the keychain item says that never leaves this device, or NULL.
void fr_arrive(const char *save, const char *mark, const char *device);
// 0 nothing, 1 the world of the backup, 2 a world.
uint32_t fr_world_standing(const FRClient *client);
// The world here cannot be read, and the backup has one.
bool fr_world_broken(const FRClient *client);

// 0 played or starting, 1 no world yet, 2 stopping, 3 stopped, 4 failed.
uint32_t fr_world(FRClient *client);
bool fr_world_wanted(FRClient *client);
void fr_world_new(FRClient *client);
void fr_world_hold(FRClient *client);

FRTransfer *fr_transfer_join(const FRClient *client, const char *device, const char *code);
FRTransfer *fr_transfer_earlier(const FRClient *client, const char *device, const char *name, bool restore);
FRTransfer *fr_transfer_backup(const FRClient *client, const char *device);
const char *fr_transfer_status(FRTransfer *transfer);
void fr_transfer_answer(FRTransfer *transfer, uint32_t answer);
bool fr_transfer_cancel(FRTransfer *transfer);
void fr_transfer_end(FRTransfer *transfer);

#endif
