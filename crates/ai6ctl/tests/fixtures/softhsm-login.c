/* Test-only PKCS#11 2.40 module. A SoftHSM token has no PIN pad, so simulate a
 * protected authentication path supplying its disposable token's fixture PIN.
 * The module is loaded only from the test's private p11-kit configuration. */
#include <dlfcn.h>
#include <stdlib.h>

typedef unsigned long Word;
typedef Word (*Function)(void);
typedef struct {
    unsigned char label[32], manufacturer[32], model[16], serial[16];
    Word flags;
} TokenInfoPrefix;
typedef Word (*GetTokenInfo)(Word, TokenInfoPrefix *);
typedef Word (*Login)(Word, Word, unsigned char *, Word);

/* The PKCS#11 v2.40 CK_FUNCTION_LIST ABI, including all 68 entries.
 * The two entries we use directly are GetTokenInfo and Login. */
typedef struct {
    unsigned char major, minor;
    Function before_token_info[6];
    GetTokenInfo token_info;
    Function before_login[11];
    Login login;
    Function after_login[49];
} FunctionList;

static FunctionList *original;
static FunctionList fixture;

static Word protected_path(Word slot, TokenInfoPrefix *info) {
    Word rv = original->token_info(slot, info);
    if (rv == 0) info->flags |= 0x100; /* CKF_PROTECTED_AUTHENTICATION_PATH */
    return rv;
}

static Word login_from_pad(Word session, Word user, unsigned char *pin, Word length) {
    unsigned char fixture_pin[] = "1234";
    if (!pin) return original->login(session, user, fixture_pin, sizeof(fixture_pin) - 1);
    return original->login(session, user, pin, length);
}

Word C_GetFunctionList(FunctionList **list) {
    if (!original) {
        void *module = dlopen(getenv("AI6_TEST_SOFTHSM_MODULE"), RTLD_NOW | RTLD_LOCAL);
        if (!module) return 5; /* CKR_GENERAL_ERROR */
        Word (*get_list)(FunctionList **) = dlsym(module, "C_GetFunctionList");
        if (!get_list || get_list(&original) != 0) return 5;
        fixture = *original;
        fixture.token_info = protected_path;
        fixture.login = login_from_pad;
    }
    *list = &fixture;
    return 0;
}
