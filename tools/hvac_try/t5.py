# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
from h import *
p=P('t5','empty.ddc')
p.call('author_scene',dict(title='Office room',levels=[dict(name='Level 1',elevation=0.0,height=3.0,mode='merge')],rooms=[dict(name='01',level='Level 1',polygon=[[0,0],[6,0],[6,5],[0,5]])]),show=80)
S='''family Split %s
category equipment
host none
ifc IfcUnitaryEquipment
param Length length type 0.9m
param Width length type 0.3m
param Height length type 0.3m
type "std"
extrude Body rect(-Length/2, -Width/2, Length/2, Width/2) z(0, Height)
connector Liquid pipe %s at(-Length/2, 0, 100mm) dir(-1, 0, 0) size(6mm)
connector Suction pipe %s at(-Length/2, 0, 180mm) dir(-1, 0, 0) size(10mm)
connector Condensate pipe sanitary at(Length/2, 0, 30mm) dir(1, 0, 0) size(20mm)
'''
p.call('load_family',{'title':'Indoor','def':S%('Indoor','refrigerant','refrigerant')},show=500)
p.call('load_family',{'title':'Indoor','def':S%('Indoor','chilled_water','chilled_water')},show=300)
p.call('load_family',{'title':'Outdoor','def':S%('Outdoor','chilled_water','chilled_water')},show=200)
p.call('place_fixtures',dict(title='Units',level=1,items=[dict(family='Split Indoor',type='std',at=[3,4.7,2.3]),dict(family='Split Outdoor',type='std',at=[3,6,0.1])]),show=300)
p.call('route_mep',dict(title='Ref',kind='refrigerant',level=1,system='Refrigerant liquid',**{'from':{'port':'comp:2/Liquid'}},to=['comp:1/Liquid']),show=500)
p.call('route_mep',dict(title='Ref as CHW',kind='chilled_water',level=1,system='Refrigerant liquid',size_mm=6,**{'from':{'port':'comp:2/Liquid'}},to=['comp:1/Liquid']),show=450)
p.call('route_mep',dict(title='Ref suction',kind='chilled_water',level=1,system='Refrigerant gas',size_mm=10,**{'from':{'port':'comp:2/Suction'}},to=['comp:1/Suction']),show=450)
p.call('route_mep',dict(title='Cond',kind='waste',level=1,system='Condensate',size_mm=20,slope_pct=1,**{'from':{'riser':[5.5,4.5]}},to=['comp:1/Condensate']),show=500)
p.call('elem_describe',{'ref':'mep:1'},show=0); print([(x['name'],x['value']) for x in p.last['result'].get('params',[])] if isinstance(p.last['result'],dict) else 0)
