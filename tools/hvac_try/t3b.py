# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
from h import *
p=P('t3')
r=p.call('query_elements',{'filter':'mep'},show=300)
p.call('delete_elements',dict(title='stray pipe',target={'refs':[x[0] for x in r['rows']]}),show=200)
p.call('delete_elements',dict(title='air-only FCU',target={'refs':['comp:1','comp:2','comp:3','comp:4']}),show=200)
for s,k,c,fr in (('CHW flow','chilled_water','ChwFlow',{'port':'comp:5/CHWS'}),('CHW return','chilled_water','ChwReturn',{'port':'comp:5/CHWR'}),('HW flow','heating','HwFlow',{'riser':[17,2]}),('HW return','heating','HwReturn',{'riser':[17.4,2]}),('Condensate','waste','Condensate',{'riser':[17.8,2]})):
    r=p.call('route_mep',dict(title=s,kind=k,level=1,system=s,**{'from':fr},to=[f'comp:{i}/{c}' for i in (6,7,8,9)]),show=0)
    print(s,p.last.get('saved'),[(v['failed'],v['runs'],v['length_m'],v['clashes'],v['z_min'],v['z_max']) for v in r['variants']][r['chosen']] if 'variants' in r else r.get('error'))
