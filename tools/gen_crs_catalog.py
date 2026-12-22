# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
"""Builds crates/io/src/site/data/crs_catalog.json: the national systems and the shift and
geoid grids they need. Data only: files are named by URL and SHA-256, nothing is copied.

    py -3 tools/gen_crs_catalog.py <work dir>     (needs pyproj and the network)

Grids: https://github.com/OSGeo/PROJ-data (copyright_and_licenses.csv, the README of each
publisher, files.geojson of https://cdn.proj.org). A grid enters only if its licence is on the
ACCEPT list below AND the file itself names the same terms. Projection parameters: EPSG
Dataset, owned by IOGP (https://epsg.org/terms-of-use.html)."""
import csv, hashlib, json, os, re, struct, sys, urllib.request
import pyproj
from pyproj import CRS, Transformer
from pyproj.database import query_crs_info
from pyproj.enums import PJType

MIRROR = "https://raw.githubusercontent.com/OSGeo/PROJ-data/master/copyright_and_licenses.csv"
CDN = "https://cdn.proj.org/"
# licence text of the list -> (text shown, URL of the terms, words the file must carry)
ACCEPT = {
    "CC-BY-4.0": ("CC BY 4.0", "https://creativecommons.org/licenses/by/4.0/", r"CC.?BY.?4|Attribution 4|CC.?BY 4"),
    "CC0-1.0": ("CC0 1.0", "https://creativecommons.org/publicdomain/zero/1.0/", r"CC0|publicdomain/zero"),
    "OGL-Canada-2.0": ("Open Government Licence - Canada 2.0", "https://open.canada.ca/en/open-government-licence-canada", r"Open Government"),
    "Data licence Germany - attribution - version 2.0": ("Data licence Germany - attribution - version 2.0", "https://www.govdata.de/dl-de/by-2-0", r"dl-de|Data licen[cs]e Germany"),
    "Open License France - https://www.etalab.gouv.fr/wp-content/uploads/2014/05/Open_Licence.pdf": ("Licence Ouverte / Open Licence (Etalab)", "https://www.etalab.gouv.fr/wp-content/uploads/2014/05/Open_Licence.pdf", r"Licen[cs]e|Etalab"),
    "Public domain": ("Public domain", "", r"public domain"),
    "BSD-2-Clause": ("BSD-2-Clause", "https://opensource.org/licenses/BSD-2-Clause", r"BSD"),
    # the wording of the mirror; no licence is named
    "Free redistribution is allowed and welcome": ("\"Free redistribution is allowed and welcome\" (wording of the PROJ-data mirror)", "https://github.com/OSGeo/PROJ-data/tree/master/de_adv", r"redistribution"),
}
# country, horizontal codes (or datum code with a filter), datum grid, geoid, vertical code
# the geoid works on the hub datum the datum grid leads to
R = lambda a, b: list(range(a, b + 1))
T = [
    ("NL", [28992], "nl_nsgi_rdtrans2018", "nl_nsgi_nlgeo2018", 5709),
    ("NL", [25831, 25832], None, "nl_nsgi_nlgeo2018", 5709),
    ("DE", R(31466, 31469), "de_adv_BETA2007", "de_bkg_gcg2016", 7837),
    ("DE", [3398, 3399], "de_geosn_NTv2_SN", "de_bkg_gcg2016", 7837),
    ("DE", [3396, 3397], "de_tlbg_thueringen_NTv2gridTH", "de_bkg_gcg2016", 7837),
    ("DE", [25832, 25833], None, "de_bkg_gcg2016", 7837),
    ("AT", R(31254, 31259) + R(31284, 31287), "at_bev_AT_GIS_GRID_2021_09_28", "at_bev_GV_Hoehengrid_plus_Geoid_V2", 5778),
    ("AT", [25832, 25833, 3416], None, "at_bev_GV_Hoehengrid_plus_Geoid_V2", 5778),
    ("CH", [21781], "ch_swisstopo_CHENyx06_ETRS", "ch_swisstopo_chgeo2004_ETRS89_LN02", 5728),
    ("BE", [31370], "be_ign_bd72lb72_etrs89lb08", "be_ign_hBG18", 5710),
    ("BE", [3812], None, "be_ign_hBG18", 5710),
    ("FR", R(27561, 27564) + R(27571, 27574), "fr_ign_ntf_r93", None, None),
    ("FR", [2154] + R(3942, 3950), None, "fr_ign_RAF20", 5720),
    ("GP", [5490], None, "fr_ign_RAGTBT2016", 5757),
    ("RE", [2975], None, "fr_ign_RAR07_bl", 5758),
    ("GF", [2972], None, "fr_ign_ggguy15", 5755),
    ("YT", [10674], None, "fr_ign_ggm23v2", 11157),
    ("PM", [4467], None, "fr_ign_ggspm06v1", 5792),
    ("PF", [3297], None, "fr_ign_ggpf10-Tahiti", 5601),
    ("NC", [3163], None, "nc_dittt_Ranc08_Circe", 9351),
    ("NC", [10314], None, "nc_dittt_RANC15", 9351),
    ("ES", [23029, 23030, 23031], "es_ign_SPED2ETV2", "es_ign_egm08-rednap", 5782),
    ("ES", [25829, 25830, 25831], None, "es_ign_egm08-rednap", 5782),
    ("ES", [4083], None, "es_ign_egm08-rednap-canarias", 9397),
    ("PT", [27493], "pt_dgt_D73_ETRS89_geo", "pt_dgt_GeodPT08", 5780),
    ("PT", [5018], "pt_dgt_DLx_ETRS89_geo", "pt_dgt_GeodPT08", 5780),
    ("PT", [3763], None, "pt_dgt_GeodPT08", 5780),
    ("IE", [2157], None, "uk_os_OSGM15_Malin", 5731),
    ("GB", [2157], None, "uk_os_OSGM15_Belfast", 5732),
    ("DK", [25832, 25833], None, "dk_sdfi_dvr90_2023", 10485),
    ("NO", [25832, 25833, 25835], None, "no_kv_HREF2018B_NN2000_EUREF89", 5941),
    ("SE", R(3006, 3018), None, "se_lantmateriet_SWEN17_RH2000", 5613),
    ("FI", [3067] + R(3873, 3885), None, "fi_nls_fin2023n2000", 3900),
    ("IS", [8088], None, "is_lmi_Icegeoid_ISN2016", 8089),
    ("IS", [5325], None, "is_lmi_Icegeoid_ISN2004", 8089),
    ("IS", [3057], None, "is_lmi_Icegeoid_ISN93", 8089),
    ("LV", [3059], None, "lv_lgia_lv14", 7700),
    ("PL", R(2176, 2180), None, "pl_gugik_geoid2021-PL-EVRF2007-NH", 9651),
    ("SI", [3794], None, "si_gurs_SLO-VRP2016-Koper", 8690),
    ("CZ", [25833], None, "cz_cuzk_CR-2005", 8357),
    ("SK", [25834], None, "sk_gku_Slovakia_ETRS89h_to_Baltic1957", 8357),
    # the list names a Latvian height for this file; its README names Famagusta 1960
    ("CY", [6312], None, "cy_dls_CY_Geoid", 7446),
    ("GL", [3184, 3183, 3182], None, "dk_sdfe_gvr2016", 8267),
    ("AU", R(20249, 20256), "au_icsm_A66_National_13_09_01", "au_ga_AUSGeoid09_V1.01", 5711),
    ("AU", R(20349, 20356), "au_icsm_National_84_02_07_01", "au_ga_AUSGeoid09_V1.01", 5711),
    ("AU", R(28349, 28356), None, "au_ga_AUSGeoid09_V1.01", 5711),
    ("AU", R(7849, 7856), None, "au_ga_AUSGeoid2020_20180201", 5711),
    ("NZ", [2193], None, "nz_linz_nzgeoid2016", 7839),
    ("CA", R(26707, 26722), "ca_nrc_ntv2_0", None, None),
    ("CA", R(22607, 22622), None, "ca_nrc_CGG2013n83", 6647),
    ("CA", [2955, 2956, 3154, 3155, 3156, 3157, 2957, 3158, 3159, 3160, 2958, 2959, 2960, 2961, 2962], None, "ca_nrc_CGG2013n83", 6647),
    ("US", ["metre", 6318], None, "us_noaa_g2018u0", 5703),
    ("MX", R(6366, 6371), None, "mx_inegi_ggm10", 5703),
    ("CO", [9377], None, "co_igac_QGeoidCOL2023", 11513),
    ("AR", R(5343, 5349), None, "ar_ign_GEOIDE-Ar16", 9255),
    ("", R(32601, 32660) + R(32701, 32760), None, "us_nga_egm96_15", 5773),
]
PLAIN = {25832, 25833, 25831, 25829, 25830, 25834, 25835, 3067, 3006, 2180, 3059, 3794, 2193, 2154, *R(28349, 28356), *R(7849, 7859), *R(32601, 32660), *R(32701, 32760)}
AREA = {"NL": "Netherlands", "DE": "Germany", "AT": "Austria", "CH": "Switzerland", "BE": "Belgium", "FR": "France", "GP": "Guadeloupe", "RE": "Reunion", "GF": "French Guiana", "YT": "Mayotte", "PM": "Saint Pierre and Miquelon", "PF": "French Polynesia Tahiti", "NC": "New Caledonia", "ES": "Spain", "PT": "Portugal", "IE": "Ireland", "GB": "Northern Ireland", "DK": "Denmark", "NO": "Norway", "SE": "Sweden", "FI": "Finland", "IS": "Iceland", "LV": "Latvia", "PL": "Poland", "SI": "Slovenia", "CZ": "Czechia", "SK": "Slovakia", "CY": "Cyprus", "GL": "Greenland", "AU": "Australia", "NZ": "New Zealand", "CA": "Canada", "US": "United States", "MX": "Mexico", "CO": "Colombia", "AR": "Argentina", "": "World"}
# national realisations of ETRS89, equal to it to centimetres
ETRS89 = {"ETRS89", "SWEREF99", "RGF93 v1", "ETRF2000-PL", "EUREF-FIN", "Slovenia 1996", "LKS-92", "IRENET95", "REGCAN95"}
LEFT_OUT = [
    ("BR", "SIRGAS and older datums, geoid", "CC BY-SA 4.0: share-alike, the owner decides"),
    ("HU", "HD72 and EOMA 1980 heights", "CC BY-SA 4.0: share-alike, the owner decides"),
    ("JP", "JGD2011 heights", "listed as CC BY 4.0, but made under a permit of the Survey Act whose reach is unclear"),
]


def get(url, path):
    if not os.path.exists(path):
        req = urllib.request.Request(url, headers={"User-Agent": "Mozilla/5.0"})
        with urllib.request.urlopen(req, timeout=300) as r, open(path + ".part", "wb") as f:
            f.write(r.read())
        os.replace(path + ".part", path)
    with open(path, "rb") as f:
        return f.read()


def tags(b):
    """The ASCII tags and layout numbers of the first image."""
    e = "<" if b[:2] == b"II" else ">"
    at = struct.unpack(e + "I", b[4:8])[0]
    out = {}
    for k in range(struct.unpack(e + "H", b[at:at + 2])[0]):
        t, y, c = struct.unpack(e + "HHI", b[at + 2 + 12 * k:at + 10 + 12 * k])
        v = b[at + 10 + 12 * k:at + 14 + 12 * k]
        if y == 2:
            o = struct.unpack(e + "I", v)[0]
            out[t] = (b[o:o + c] if c > 4 else v[:c]).rstrip(b"\0").decode("utf-8", "replace")
        elif c == 1 and y in (3, 4):
            out[t] = struct.unpack(e + ("H" if y == 3 else "I"), v[:2] if y == 3 else v)[0]
    return out


def extent(b):
    """West, south, east, north of the images together, to a cell."""
    e, box = ("<" if b[:2] == b"II" else ">"), None
    at = struct.unpack(e + "I", b[4:8])[0]
    while at:
        n, v = struct.unpack(e + "H", b[at:at + 2])[0], {}
        for k in range(n):
            t, y, c = struct.unpack(e + "HHI", b[at + 2 + 12 * k:at + 10 + 12 * k])
            raw = b[at + 10 + 12 * k:at + 14 + 12 * k]
            if t in (256, 257):
                v[t] = struct.unpack(e + ("H" if y == 3 else "I"), raw[:2] if y == 3 else raw)[0]
            elif t in (33550, 33922):
                o = struct.unpack(e + "I", raw)[0]
                v[t] = struct.unpack(e + "%dd" % c, b[o:o + 8 * c])
        x0, y1, dx, dy = v[33922][3], v[33922][4], v[33550][0], v[33550][1]
        r = [x0, y1 - dy * (v[257] - 1), x0 + dx * (v[256] - 1), y1]
        box = r if box is None else [min(box[0], r[0]), min(box[1], r[1]), max(box[2], r[2]), max(box[3], r[3])]
        at = struct.unpack(e + "I", b[at + 2 + 12 * n:at + 6 + 12 * n])[0]
    return box


def plane(crs):
    c = crs.to_json_dict()["conversion"]
    conv = lambda p: p["value"] * (p["unit"]["conversion_factor"] * 57.29577951308232 if isinstance(p.get("unit"), dict) and p["unit"]["type"] == "AngularUnit" else 1.0)
    p = {q["name"]: conv(q) for q in c["parameters"]}
    m = c["method"]["name"]
    pm = crs.prime_meridian.longitude * crs.prime_meridian.unit_conversion_factor * 57.29577951308232
    g = lambda *n: next(p[k] for k in n if k in p)
    r = lambda v: float(repr(round(v, 11)))
    la = p.get("Latitude of natural origin", p.get("Latitude of false origin"))
    if m == "Transverse Mercator":
        return ["tm", r(la), r(g("Longitude of natural origin") + pm), g("Scale factor at natural origin"), g("False easting"), g("False northing")]
    if m == "Oblique Stereographic":
        return ["stereo", r(la), r(g("Longitude of natural origin") + pm), g("Scale factor at natural origin"), g("False easting"), g("False northing")]
    if m == "Lambert Conic Conformal (1SP)":
        return ["lcc1", r(la), r(g("Longitude of natural origin") + pm), g("Scale factor at natural origin"), g("False easting"), g("False northing")]
    if m == "Lambert Conic Conformal (2SP)":
        return ["lcc2", r(la), r(g("Longitude of false origin") + pm), r(g("Latitude of 1st standard parallel")), r(g("Latitude of 2nd standard parallel")), g("Easting at false origin"), g("Northing at false origin")]
    if m == "Hotine Oblique Mercator (variant B)" and crs.to_epsg() == 21781:
        return ["swiss", r(p["Latitude of projection centre"]), r(p["Longitude of projection centre"]), g("Easting at projection centre"), g("Northing at projection centre")]
    return None


def main(work):
    os.makedirs(work, exist_ok=True)
    lic = {r["filename"]: r for r in csv.DictReader(get(MIRROR, work + "/lic.csv").decode("utf-8").splitlines())}
    feats = json.loads(get(CDN + "files.geojson", work + "/files.geojson").decode("utf-8", "replace"))["features"]
    files = {f["properties"]["name"]: f["properties"] for f in feats}
    pyproj.datadir.append_data_dir(work)
    grids, systems, refs = {}, [], []

    def grid(gid):
        if gid is None or gid in grids:
            return
        n = gid + ".tif"
        l, p = lic[n], files[n]
        name, url, words = ACCEPT[l["license"]]
        b = get(CDN + n, work + "/" + n)
        assert hashlib.sha256(b).hexdigest() == p["sha256sum"], n
        t = tags(b)
        own = t.get(33432, "")
        said = bool(re.search(words, own, re.I))
        print(("ok   " if said else "CHECK"), gid, "| list:", l["license"][:44], "| file:", own[:150].replace("\n", " "), "| comp", t.get(259), "pred", t.get(317), "bands", t.get(277))
        grids[gid] = {"id": gid, "url": CDN + n, "sha256": p["sha256sum"], "bytes": len(b), "publisher": l["copyright"], "license": name, "license_url": url, "attribution": own or l["copyright"]}

    for country, codes, dg, geoid, vert in T:
        grid(dg); grid(geoid)
        if codes[0] == "metre":
            sel = []
            for i in query_crs_info("EPSG", PJType.PROJECTED_CRS):
                c = CRS.from_epsg(int(i.code))
                a = c.area_of_use
                if c.geodetic_crs.to_epsg() == codes[1] and {x.unit_name for x in c.axis_info} == {"metre"} and a and a.west > -130 and a.east < -65 and a.south > 24 and a.north < 50:
                    sel.append(int(i.code))
            codes = sorted(set(sel))
        for code in codes:
            c = CRS.from_epsg(code)
            q = plane(c)
            if q is None or {x.unit_name for x in c.axis_info} != {"metre"}:
                print("skipped", code, c.name, c.coordinate_operation.method_name)
                continue
            e = c.ellipsoid
            inv = e.inverse_flattening
            key = f"EPSG:{code}+{vert}" if code in PLAIN or any(s["code"] == f"EPSG:{code}" for s in systems) else f"EPSG:{code}"
            assert not any(s["code"] == key for s in systems), key
            try:
                v = CRS.from_epsg(vert).name if vert else ""
            except pyproj.exceptions.CRSError:
                v = files[geoid + ".tif"]["target_crs_name"]  # newer than the local database
            systems.append({"code": key, "name": c.name, "country": country, "area": AREA[country], "ell": [e.semi_major_metre, inv], "plane": q, "vertical": f"EPSG:{vert}" if vert else "", "heights": v, "datum": dg or "", "geoid": geoid or "", "hub": hub(c, dg)})
            refs.append(ref(c, key, dg, geoid, work))
    out = {"source": "Grids: PROJ-data mirror, each under the terms of its publisher. Projection parameters: EPSG Dataset, owned by IOGP, https://epsg.org/terms-of-use.html", "left_out": [{"country": a, "what": b, "why": c} for a, b, c in LEFT_OUT], "grids": sorted(grids.values(), key=lambda g: g["id"]), "systems": systems}
    lines = lambda k: ",\n  ".join(json.dumps(x, ensure_ascii=False) for x in out[k])
    text = "{\n \"source\": %s,\n \"left_out\": [\n  %s\n ],\n \"grids\": [\n  %s\n ],\n \"systems\": [\n  %s\n ]\n}\n" % (json.dumps(out["source"]), lines("left_out"), lines("grids"), lines("systems"))
    open(work + "/crs_catalog.json", "w", encoding="utf-8", newline="\n").write(text)
    open(work + "/crs_catalog_refs.json", "w", encoding="utf-8", newline="\n").write("[\n " + ",\n ".join(json.dumps(r) for r in refs if r) + "\n]\n")
    print(len(grids), "grids", len(systems), "systems", len(refs), "refs; bytes", len(text))


def hub(c, dg):
    if dg:
        t = {"au": "GDA94", "ca": "NAD83"}.get(dg[:2], "ETRS89")
        return t
    n = c.geodetic_crs.name
    return "ETRS89" if n in ETRS89 else n


def ref(c, key, dg, geoid, work):
    """A position inside the area of use computed by PROJ: national position without the
    grids, and with them (hub longitude, latitude, height -> E, N, H)."""
    a = c.area_of_use
    s = c.to_proj4()
    s = re.sub(r"\+(towgs84|nadgrids|type|units|no_defs|datum)(=\S+)?", " ", s)
    e = c.ellipsoid
    s = re.sub(r"\+ellps=\S+", "", s) + f" +a={e.semi_major_metre} +rf={e.inverse_flattening!r}"
    s = re.sub(r"\+pm=\S+", f"+pm={c.prime_meridian.longitude * c.prime_meridian.unit_conversion_factor * 57.29577951308232!r}", s)
    lon0 = plane(c)[2]
    r = None
    box = [max(a.west, lon0 - 4), a.south, min(a.east, lon0 + 4), a.north] if a.west < a.east else [lon0 - 3, a.south, lon0 + 3, a.north]
    for g in (dg, geoid):
        if g:
            w, so, ea, no = extent(open(f"{work}/{g}.tif", "rb").read())
            if w > 180:
                w, ea = w - 360, ea - 360
            box = [max(box[0], w), max(box[1], so), min(box[2], ea), min(box[3], no)]
    if box[0] >= box[2] or box[1] >= box[3]:
        box = [a.west, a.south, a.east, a.north]
    at = [i / 24 for i in (12, 9, 15, 6, 18, 11, 4, 20, 13, 8, 16, 2, 22)]
    for f in ((u, v) for u in at for v in at):
        lon, lat = round(box[0] + (box[2] - box[0]) * f[0], 3), round(box[1] + (box[3] - box[1]) * f[1], 3)
        steps = ["+proj=pipeline", "+step +proj=unitconvert +xy_in=deg +xy_out=rad"]
        if dg:
            steps.append(f"+step +inv +proj=hgridshift +grids={dg}.tif")
        x0, y0 = Transformer.from_pipeline(f"+proj=pipeline +step +proj=unitconvert +xy_in=deg +xy_out=rad +step {s}").transform(lon, lat)
        x, y = Transformer.from_pipeline(" ".join(steps) + f" +step {s}").transform(lon, lat)
        h = 0.0
        if geoid:
            h = Transformer.from_pipeline(f"+proj=pipeline +step +proj=unitconvert +xy_in=deg +xy_out=rad +step +inv +proj=vgridshift +grids={geoid}.tif +multiplier=1").transform(lon, lat, 100.0)[2]
        if r is None:
            r = {"code": key, "plain": [lon, lat, round(x0, 4), round(y0, 4)]}
        if all(abs(q) < 1e12 for q in (x, y, h)):
            r["grid"] = [lon, lat, 100.0, round(x, 4), round(y, 4), round(h, 4) if geoid else None]
            return r
    print("no reference with grids:", key)
    return r


if __name__ == "__main__":
    main(sys.argv[1])
