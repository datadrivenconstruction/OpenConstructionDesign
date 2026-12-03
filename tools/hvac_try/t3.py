# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
from h import *
p=P('t3','empty.ddc')
p.call('author_scene',dict(title='Office',levels=[dict(name='Level 1',elevation=0.0,height=4.0,mode='merge')],rooms=[dict(name='01 Office',level='Level 1',polygon=[[0,0],[16,0],[16,10],[0,10]]),dict(name='02 Plant',level='Level 1',polygon=[[16,0],[22,0],[22,10],[16,10]])]),show=100)
p.call('place_fixtures',dict(title='FCU',level=1,items=[dict(family='Fan Coil Unit',type='FC-04',at=[x,y,2.7]) for x in (4,12) for y in (3,7)]),show=250)
p.call('place_fixtures',dict(title='Chiller',level=1,items=[dict(family='Chiller',type='x',at=[19,5])]),show=350)
r=p.call('family_find',{'query':'chiller'},show=400)
ch=r['families'][0]['types'][0]
p.call('place_fixtures',dict(title='Chiller',level=1,items=[dict(family='Chiller',type=ch,at=[19,5])]),show=250)
p.call('route_mep',dict(title='CHW flow',kind='chilled_water',level=1,system='CHW flow',**{'from':{'port':'comp:5/CHWS'}}),show=350)
p.call('route_mep',dict(title='CHW flow',kind='chilled_water',level=1,system='CHW flow',**{'from':{'riser':[17,2]}},to=['comp:1','comp:2']),show=350)
p.call('route_mep',dict(title='LTHW',kind='heating',level=1,system='LTHW',**{'from':{'riser':[17,2]}},to=['comp:1']),show=300)
FCU4='''family Fan Coil 4P
category equipment
host ceiling
ifc IfcUnitaryEquipment
param Length length type 1m
param Width length type 0.6m
param Height length type 0.25m
type "FC4P-1000"
extrude Body rect(-Length/2, -Width/2, Length/2, Width/2) z(0, Height)
connector ChwFlow pipe chilled_water at(Length/2, -200mm, 100mm) dir(1, 0, 0) size(20mm)
connector ChwReturn pipe chilled_water at(Length/2, -100mm, 100mm) dir(1, 0, 0) size(20mm)
connector HwFlow pipe heating at(Length/2, 50mm, 100mm) dir(1, 0, 0) size(15mm)
connector HwReturn pipe heating at(Length/2, 150mm, 100mm) dir(1, 0, 0) size(15mm)
connector Condensate pipe sanitary at(Length/2, 250mm, 30mm) dir(1, 0, 0) size(20mm)
'''
p.call('family_validate',{'def':FCU4},show=400)
p.call('load_family',{'title':'4 pipe FCU','def':FCU4},show=500)
p.call('place_fixtures',dict(title='FCU4',level=1,items=[dict(family='Fan Coil 4P',type='FC4P-1000',at=[x,y,2.7]) for x in (4,10) for y in (3,7)]),show=400)
