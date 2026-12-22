// The app is the Rust crate in phone/. Its entry point starts UIKit and never returns.
void baton_phone_main(void);

int main(void) {
    baton_phone_main();
    return 0;
}
