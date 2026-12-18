# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
import os, sys, unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import i18n_work  # noqa: E402


class Registry(unittest.TestCase):
    def test_rows_of_the_rust_registry(self):
        src = '    En "en" false,\n    PtBr "pt-BR" false,\n    Ar "ar" true,\n'
        self.assertEqual(i18n_work.locale_codes(src), ["en", "pt-BR", "ar"])

    def test_real_registry_has_45_locales(self):
        codes = i18n_work.locales()
        self.assertEqual(len(codes), 45)
        self.assertEqual(codes[:2], ["en", "ru"])


class Hashes(unittest.TestCase):
    def test_cmd_noeffect_keys_are_hashed_in_every_locale(self):
        # a translated key without a hash counts as never applied and is re-translated
        en = i18n_work.read(i18n_work.DATA / "en" / "cmd_noeffect.json")
        for loc in i18n_work.locales():
            if loc == "en":
                continue
            have = i18n_work.read(i18n_work.target(loc, "cmd_noeffect"))
            hs = i18n_work.load_hashes(loc)
            for k in have:
                self.assertEqual(hs.get(k), i18n_work.h(en[k]), f"{loc}: {k}")


if __name__ == "__main__":
    unittest.main()
