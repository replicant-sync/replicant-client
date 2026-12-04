/* Links libreplicant_client like a release consumer that never calls replicant_get_version.
   CI then checks the stripped binary still carries the version marker.
   Opening a database runs openDatabase -> sqlite3_overload_function, which crashed 0.8.0 on Linux. */
#include <stdio.h>
#include <stdint.h>
#include "replicant.h"

/* bundled SQLite: entonal-common Migration.cpp links these */
typedef struct sqlite3 sqlite3;
const char* sqlite3_libversion(void);
int sqlite3_open(const char* filename, sqlite3** db);
int sqlite3_close(sqlite3* db);

int main(void) {
    sqlite3* db = NULL;
    if (sqlite3_open(":memory:", &db) != 0) {
        printf("sqlite3_open failed\n");
        return 1;
    }
    sqlite3_close(db);
    printf("abi %u sqlite %s\n", (unsigned)replicant_abi_version(), sqlite3_libversion());
    return 0;
}
