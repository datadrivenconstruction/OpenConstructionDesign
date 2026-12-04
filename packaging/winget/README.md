Winget manifest template (schema 1.6). Not submitted anywhere yet.

Fill the placeholders per release, then validate and submit to microsoft/winget-pkgs:

    python packaging/winget/render.py 1.7.1 <sha256 of the setup exe> out/

The installer is unsigned, so winget shows no publisher trust; users may see a SmartScreen prompt.
