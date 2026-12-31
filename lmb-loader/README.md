# LMB throw loader

Starts `viper_melee_throw_lock_on.dll`, `viper_save_now.dll`, `viper_outfit_swap.dll`, `viper_phone_dialer.dll` and
`viper_call_vehicle.dll` (those present in `%LOCALAPPDATA%\VIper\mods`) inside LMB. VIper 0.3.15's
own loader doesn't find the game there: LMB runs it at a random address and with a larger image.

Put `lmb_throw_loader.dll` in LMB's `mods` folder. It writes `lmb_throw_loader.log` beside itself.
Only game build 1.0.2.1 is accepted. Delete the DLL to undo everything.

Test, against the installed files and without starting the game:
`LARP_EXE=<...\larp.exe> MOD_DLL=<...\viper_melee_throw_lock_on.dll> MOD_DLL_2=<...\viper_save_now.dll> MOD_DLL_3=<...\viper_outfit_swap.dll> MOD_DLL_4=<...\viper_phone_dialer.dll> MOD_DLL_5=<...\viper_call_vehicle.dll> cargo test --release`
