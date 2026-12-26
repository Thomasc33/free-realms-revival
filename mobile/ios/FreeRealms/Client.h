// The Rust client, `app/src/ios.rs`. Call everything from the main thread.
#ifndef FR_CLIENT_H
#define FR_CLIENT_H
#include <stdbool.h>
#include <stdint.h>
#include "Fetch.h"

typedef struct FRClient FRClient;
#include "Transfer.h"

FRClient *fr_start(void *layer, const char *folder, const char *save, uint32_t width, uint32_t height);
const char *fr_problem(void);
bool fr_open(FRClient *client, const char *folder);
bool fr_ready(const FRClient *client);
void fr_resize(FRClient *client, uint32_t width, uint32_t height, float scale, float left, float top, float right,
               float bottom);
void fr_touch(FRClient *client, uint64_t id, uint32_t phase, float x, float y);
void fr_release(FRClient *client);
void fr_can_tilt(FRClient *client);
bool fr_wants_tilt(const FRClient *client);
void fr_tilt(FRClient *client, float x, float y, float z);
void fr_leave(FRClient *client);
bool fr_saving(const FRClient *client);
void fr_low_memory(FRClient *client);
void fr_calm(FRClient *client, bool on);
void fr_stop(FRClient *client);
bool fr_typing(FRClient *client);
/// Where the player writes, in points. `entry`: 0 sentences, 1 a first name, 2 a last name, 3 a word, 4 a number.
typedef struct { float x, y, width, height, em; uint32_t entry; } FRPlace;
bool fr_line(const FRClient *client, FRPlace *place);
void fr_keyboard(FRClient *client, float covered);
char *fr_letters(const FRClient *client);
char *fr_text(const FRClient *client);
void fr_free_text(char *text);
void fr_write(FRClient *client, const char *line);
void fr_leave_line(FRClient *client, const char *line);
void fr_say(FRClient *client, const char *line);
void fr_frame(FRClient *client, float dt);

#endif
