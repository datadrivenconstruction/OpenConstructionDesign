// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
// Which devices open the browser editor view only, and the line that says so. One rule for every page.

/** Touch without a mouse, trackpad or pen. The size of window or screen does not count: a narrow window,
 * a zoomed page and a scaled laptop screen edit, and so does a tablet with a trackpad. */
export function lookOnly(w = globalThis) {
  return w.navigator?.maxTouchPoints > 0 && !w.matchMedia?.("(any-pointer: fine)").matches;
}

// said, button, close
const T = {
  en: ["View only on this device", "Edit anyway", "Close"],
  ar: ["للعرض فقط على هذا الجهاز", "التعديل على أي حال", "إغلاق"],
  bg: ["Само преглед на това устройство", "Редактиране въпреки това", "Затваряне"],
  bn: ["এই ডিভাইসে শুধু দেখা যায়", "তবুও সম্পাদনা করুন", "বন্ধ করুন"],
  cs: ["Na tomto zařízení jen k prohlížení", "Přesto upravovat", "Zavřít"],
  da: ["Kun visning på denne enhed", "Rediger alligevel", "Luk"],
  de: ["Auf diesem Gerät nur Ansicht", "Trotzdem bearbeiten", "Schließen"],
  el: ["Μόνο προβολή σε αυτή τη συσκευή", "Επεξεργασία ούτως ή άλλως", "Κλείσιμο"],
  es: ["Solo lectura en este dispositivo", "Editar de todos modos", "Cerrar"],
  et: ["Selles seadmes ainult vaatamiseks", "Muuda siiski", "Sulge"],
  fa: ["در این دستگاه فقط مشاهده", "با این حال ویرایش شود", "بستن"],
  fi: ["Tällä laitteella vain katselu", "Muokkaa silti", "Sulje"],
  fil: ["Pagtingin lang sa device na ito", "I-edit pa rin", "Isara"],
  fr: ["Lecture seule sur cet appareil", "Modifier quand même", "Fermer"],
  he: ["צפייה בלבד במכשיר זה", "לערוך בכל זאת", "סגירה"],
  hi: ["इस डिवाइस पर केवल देखने के लिए", "फिर भी संपादित करें", "बंद करें"],
  hr: ["Na ovom uređaju samo pregled", "Ipak uredi", "Zatvori"],
  hu: ["Ezen az eszközön csak megtekintés", "Szerkesztés mégis", "Bezárás"],
  id: ["Hanya lihat di perangkat ini", "Tetap edit", "Tutup"],
  it: ["Sola visualizzazione su questo dispositivo", "Modifica comunque", "Chiudi"],
  ja: ["このデバイスでは表示のみ", "それでも編集する", "閉じる"],
  kk: ["Бұл құрылғыда тек қарау", "Бәрібір өңдеу", "Жабу"],
  ko: ["이 기기에서는 보기 전용", "그래도 편집", "닫기"],
  ky: ["Бул түзмөктө көрүү гана", "Баары бир түзөтүү", "Жабуу"],
  mn: ["Энэ төхөөрөмж дээр зөвхөн үзнэ", "Гэсэн ч засах", "Хаах"],
  nl: ["Alleen bekijken op dit apparaat", "Toch bewerken", "Sluiten"],
  no: ["Bare visning på denne enheten", "Rediger likevel", "Lukk"],
  pl: ["Na tym urządzeniu tylko podgląd", "Edytuj mimo to", "Zamknij"],
  pt: ["Somente visualização neste dispositivo", "Editar mesmo assim", "Fechar"],
  ro: ["Doar vizualizare pe acest dispozitiv", "Editează oricum", "Închide"],
  ru: ["На этом устройстве только просмотр", "Всё равно редактировать", "Закрыть"],
  sv: ["Endast visning på den här enheten", "Redigera ändå", "Stäng"],
  th: ["ดูได้อย่างเดียวบนอุปกรณ์นี้", "แก้ไขต่อไป", "ปิด"],
  tr: ["Bu cihazda yalnızca görüntüleme", "Yine de düzenle", "Kapat"],
  uk: ["На цьому пристрої лише перегляд", "Усе одно редагувати", "Закрити"],
  ur: ["اس ڈیوائس پر صرف دیکھنے کے لیے", "پھر بھی ترمیم کریں", "بند کریں"],
  uz: ["Bu qurilmada faqat ko'rish", "Baribir tahrirlash", "Yopish"],
  vi: ["Chỉ xem trên thiết bị này", "Vẫn chỉnh sửa", "Đóng"],
  zh: ["此设备上仅供查看", "仍要编辑", "关闭"],
};
const SAME = { nb: "no", nn: "no", iw: "he", tl: "fil" };

/** The line at the bottom of `parent`; `onEdit` runs when the person chooses to edit all the same. */
export function lookOnlyNote(parent, { lang = "en", dark = false, onEdit, onClose }) {
  const base = String(lang || "en").toLowerCase().split(/[-_]/)[0];
  const code = SAME[base] || base;
  const [said, edit, close] = T[code] || T.en;
  const box = document.createElement("div");
  box.setAttribute("role", "status");
  box.setAttribute("dir", ["ar", "fa", "he", "ur"].includes(code) ? "rtl" : "ltr");
  box.style.cssText = `position:absolute;inset:auto 12px 64px;width:fit-content;margin:0 auto;z-index:1;display:flex;align-items:center;gap:8px;padding:4px 4px 4px 14px;border-radius:8px;font:14px/1.3 system-ui,sans-serif;box-shadow:0 2px 12px #0004;background:${dark ? "#262626" : "#fff"};color:${dark ? "#eee" : "#222"}`;
  const text = document.createElement("span");
  text.textContent = said;
  const button = (label, hint, css, fn) => {
    const b = document.createElement("button");
    b.setAttribute("type", "button");
    b.setAttribute("aria-label", hint);
    b.style.cssText = `min-height:44px;padding:6px 12px;border:0;border-radius:6px;font:inherit;cursor:pointer;${css}`;
    b.textContent = label;
    b.addEventListener("click", () => {
      box.remove();
      fn?.();
    });
    return b;
  };
  box.append(text, button(edit, edit, "background:#2f6fde;color:#fff", onEdit), button("×", close, "min-width:44px;background:transparent;color:inherit", onClose));
  parent.appendChild(box);
  return box;
}
