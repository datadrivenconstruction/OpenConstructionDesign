# SPDX-License-Identifier: AGPL-3.0-only
# SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
from h import *
p=P('t6','empty.ddc')
p.call('author_scene',dict(title='Plant',levels=[dict(name='Level 1',elevation=0.0,height=3.5,mode='merge')],rooms=[dict(name='01 Plant',level='Level 1',polygon=[[0,0],[8,0],[8,5],[0,5]])]),show=80)
H='''family Heat Pump
category equipment
host floor
ifc IfcUnitaryEquipment
param Length length type 1.0m
param Width length type 0.8m
param Height length type 1.6m
type "20 kW"
extrude Body rect(-Length/2, -Width/2, Length/2, Width/2) z(0, Height)
connector Flow pipe heating at(Length/2, -200mm, 1.2m) dir(1, 0, 0) size(32mm)
connector Return pipe heating at(Length/2, 200mm, 400mm) dir(1, 0, 0) size(32mm)
'''
p.call('load_family',{'title':'HP','def':H},show=200)
p.call('place_fixtures',dict(title='Plant',level=1,items=[dict(family='Heat Pump',type='20 kW',at=[1,2.5]),dict(family='Pressure Vessel',type='DN80 1200x2400',at=[5,3.8]),dict(family='Centrifugal Pump',type='DN65 900x400',at=[3,1]),dict(family='Pressure Vessel',type='DN80 1200x2400',at=[7,3.8])]),show=300)
p.call('route_mep',dict(title='HP flow',kind='heating',level=1,system='Primary flow',size_mm=32,**{'from':{'port':'comp:1/Flow'}},to=['comp:2/Inlet']),show=400)
p.call('route_mep',dict(title='HP return',kind='heating',level=1,system='Primary return',size_mm=32,**{'from':{'port':'comp:1/Return'}},to=['comp:2/Outlet']),show=400)
p.call('route_mep',dict(title='to pump',kind='heating',level=1,system='Secondary flow',**{'from':{'port':'comp:2/Outlet'}},to=['comp:3/Suction']),show=400)
p.call('route_mep',dict(title='expansion',kind='heating',level=1,system='Primary return',size_mm=25,**{'from':{'run':'mep:1'}},to=['comp:4/Inlet']),show=400)
p.call('mate_connectors',dict(title='mate',a=dict(elem='comp:2',connector='Outlet'),b=dict(elem='comp:3',connector='Suction')),show=400)
p.call('elem_describe',{'ref':'comp:4'},show=0); print(str(p.last['result'])[:200])
p.call('query_elements',{'filter':'mep'},show=300)
